//! The Hyperedge tool: hand-annotated hyperedges built by clicking nodes along a hypha, routed
//! along the straightest path; their geometry, and how much of the network they cover.

use crate::annotations::{Annotations, ManualHyperedge, Op};
use crate::store::{RouteEdge, Store};
use std::collections::HashSet;

/// Edges the tool may route over at timepoint `t`: appeared, not excluded or a duplicate, and
/// not already in another of the author's hyperedges (`active` may reuse its own). An edge with
/// split nodes on it comes as its pieces, each under the edge's own id.
pub fn usable_edges(store: &Store, a: &Annotations, t: f32, active: Option<i64>) -> Vec<RouteEdge> {
    let owner = a.hyperedge_owner();
    let free = |id: i64| owner.get(&id).is_none_or(|&h| Some(h) == active);
    let usable = |e: usize| store.edge_t[e] <= t && !a.excluded.contains(&e) && !a.duplicate_of.contains_key(&e) && free(e as i64);
    let split: HashSet<usize> = a.splits.iter().map(|n| n.edge_id).collect();
    let whole = (0..store.n_edges().min(store.edge_nodes.len()))
        .filter(|&e| !split.contains(&e) && usable(e))
        .map(|e| store.route_edge(e));
    let pieces = a
        .split_pieces(store)
        .into_iter()
        .filter(|p| usable(p.edge))
        .map(|p| store.route_piece(p.edge, (p.a, p.s_a), (p.b, p.s_b)));
    let appeared = |n: i64| a.node_at(store, n).filter(|x| x.1 <= t).map(|x| (n, x.0));
    let added = a
        .added
        .iter()
        .filter(|x| free(x.id))
        .filter_map(|x| Some(RouteEdge::straight(x.id, appeared(x.u)?, appeared(x.v)?)));
    whole.chain(pieces).chain(added).collect()
}

/// Travel direction on arrival at the tip of `h`.
fn heading(store: &Store, a: &Annotations, h: &ManualHyperedge) -> Option<[f32; 2]> {
    let (e, from, to) = h.steps().last()?;
    let step = match a.step_span(store, e, from, to) {
        Some((s0, s1)) => store.route_piece(e as usize, (from, s0), (to, s1)),
        None => RouteEdge::straight(e, (from, a.node_at(store, from)?.0), (to, a.node_at(store, to)?.0)),
    };
    Some([-step.dir_v[0], -step.dir_v[1]])
}

/// True when some new step covers a stretch of an edge that `h` already runs over.
fn runs_back(store: &Store, a: &Annotations, h: &ManualHyperedge, new: &ManualHyperedge) -> bool {
    let span = |(e, from, to): (i64, i64, i64)| {
        a.step_span(store, e, from, to).map_or((f32::NEG_INFINITY, f32::INFINITY), |(x, y)| (x.min(y), x.max(y)))
    };
    new.steps().any(|n| {
        h.steps().filter(|o| o.0 == n.0).any(|o| {
            let ((a0, a1), (b0, b1)) = (span(n), span(o));
            a0 < b1 && b0 < a1
        })
    })
}

/// The id of the nearest node within `radius` µm of `at` that has appeared by `t`: a store
/// node or one of the author's split nodes.
pub fn pick_node(store: &Store, a: &Annotations, at: [f32; 2], radius: f32, t: f32) -> Option<i64> {
    let node = store.pick_node(at, radius, t).map(|n| store.node_ids[n]);
    let dist = |id: i64| a.node_at(store, id).filter(|x| x.1 <= t).map(|(p, _)| (p[0] - at[0]).hypot(p[1] - at[1]));
    node.into_iter()
        .chain(a.splits.iter().map(|n| n.id))
        .filter_map(|id| Some((id, dist(id)?)))
        .filter(|x| x.1 <= radius)
        .min_by(|x, y| x.1.total_cmp(&y.1))
        .map(|x| x.0)
}

/// What a click on node `node` does with the Hyperedge tool: extend `active` along the
/// straightest free path to it, or, with none active, start a new hyperedge there (a branch
/// of the hyperedge passing through it, if any). Returns the edit and the hyperedge now active.
pub fn click_node(store: &Store, a: &Annotations, active: Option<i64>, node: i64, t: f32) -> Result<(Option<Op>, i64), String> {
    match active.and_then(|id| Some((id, a.hyperedges.get(&id)?))) {
        Some((id, h)) => {
            let tip = h.tip().ok_or("empty hyperedge")?;
            if tip == node {
                return Ok((None, id));
            }
            let edges = usable_edges(store, a, t, Some(id));
            let (nodes, ids) = crate::store::straightest(&edges, tip, node, heading(store, a, h))
                .ok_or_else(|| format!("no free path from node {tip} to node {node}"))?;
            let new = ManualHyperedge { nodes, edges: ids, ..Default::default() };
            if runs_back(store, a, h, &new) {
                return Err("that path runs back over this hyperedge".into());
            }
            Ok((Some(Op::SetManualHyperedges(vec![(id, Some(h.extended(&new.nodes, &new.edges)))])), id))
        }
        None => {
            let id = a.next_hyperedge_id();
            let mut changes = vec![];
            let parent = a.hyperedge_through(node).or_else(|| {
                // a hypha traced before this bridge was drawn runs over the split node: name it there
                let (p, i) = a.step_over_split(store, node)?;
                changes.push((p, Some(a.hyperedges[&p].with_node(i, node))));
                Some(p)
            });
            let h = ManualHyperedge { parent, branch_node: parent.map(|_| node), ..ManualHyperedge::starting_at(node) };
            changes.push((id, Some(h)));
            Ok((Some(Op::SetManualHyperedges(changes)), id))
        }
    }
}

/// Pipeline hyperedge `h` copied as a new hand-annotated one (base = its older end); its
/// edges must form one chain that none of the author's hyperedges has claimed.
pub fn copy_pipeline(store: &Store, a: &Annotations, h: i64) -> Result<Op, String> {
    let edges = store.hyperedge_edges(h);
    let owner = a.hyperedge_owner();
    if let Some(e) = edges.iter().find(|&&e| owner.contains_key(&(e as i64))) {
        return Err(format!("edge {e} is already in your hyperedge M{}", owner[&(*e as i64)]));
    }
    let (nodes, ids) = store.chain_of(&edges).ok_or_else(|| format!("hyperedge {h} branches or is broken: trace it by hand"))?;
    let new = ManualHyperedge { name: format!("from H{h}"), nodes, edges: ids, ..Default::default() };
    Ok(Op::SetManualHyperedges(vec![(a.next_hyperedge_id(), Some(new))]))
}

/// Each step of `h` with its geometry walked from base to tip (a split edge's piece, added
/// edges straight) and the timepoint it appears at.
pub fn pieces(store: &Store, a: &Annotations, h: &ManualHyperedge) -> Vec<(f32, Vec<[f32; 2]>)> {
    h.steps()
        .filter_map(|(e, from, to)| {
            if let Some((s0, s1)) = a.step_span(store, e, from, to) {
                return Some((store.edge_t[e as usize], store.sub_arc(e as usize, s0, s1)));
            }
            let ((p, tp), (q, tq)) = (a.node_at(store, from)?, a.node_at(store, to)?);
            Some((tp.max(tq), vec![p, q]))
        })
        .collect()
}

/// The polyline of `h`, base to tip.
pub fn polyline(store: &Store, a: &Annotations, h: &ManualHyperedge) -> Vec<[f32; 2]> {
    pieces(store, a, h).into_iter().flat_map(|(_, p)| p).collect()
}

/// Length (µm) of a hyperedge.
pub fn length(store: &Store, a: &Annotations, h: &ManualHyperedge) -> f32 {
    h.steps().filter_map(|s| a.step_length(store, s)).sum()
}

/// Pipeline length that has appeared by `t` and is not flagged, and the part of it in the
/// author's hyperedges (µm).
pub fn coverage(store: &Store, a: &Annotations, t: f32) -> (f32, f32) {
    let counts = |e: usize| e < store.n_edges() && store.edge_t[e] <= t && !a.excluded.contains(&e) && !a.duplicate_of.contains_key(&e);
    let total = (0..store.n_edges()).filter(|&e| counts(e)).map(|e| store.edge_length_um[e]).sum();
    let steps = a.hyperedges.values().flat_map(ManualHyperedge::steps).filter(|s| counts(s.0 as usize));
    (total, steps.filter_map(|s| a.step_length(store, s)).sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::{AddedEdge, SPLIT_NODE_ID_START, SplitNode};
    use std::collections::HashMap;

    /// A plus-shaped junction at node 2: 1 (west) - 2 - 3 (east), 4 (north) - 2 - 5 (south).
    fn plus() -> Store {
        let mut s = Store::default();
        s.node_ids = vec![1, 2, 3, 4, 5];
        s.node_pos = vec![[0.0, 0.0], [100.0, 0.0], [200.0, 0.0], [100.0, -100.0], [100.0, 100.0]];
        s.node_t = vec![0.0; 5];
        s.node_index = s.node_ids.iter().enumerate().map(|(i, &n)| (n, i)).collect::<HashMap<_, _>>();
        s.edge_nodes = vec![[1, 2], [2, 3], [4, 2], [2, 5]];
        let pts = |e: [i64; 2]| [s.node_pos[s.node_index[&e[0]]], s.node_pos[s.node_index[&e[1]]]];
        let arcs: Vec<[[f32; 2]; 2]> = s.edge_nodes.iter().map(|&e| pts(e)).collect();
        s.arcs.points = arcs.iter().flatten().copied().collect();
        s.arcs.offsets = (0..=4).map(|i| 2 * i).collect();
        s.edge_length_um = vec![100.0; 4];
        s.edge_t = vec![0.0; 4];
        s.hyperedge = vec![7, 7, 8, 8];
        s
    }

    fn apply(a: &mut Annotations, op: Option<Op>) {
        if let Some(op) = op {
            a.edit(op);
        }
    }

    #[test]
    fn trace_a_hypha_then_a_crossing_one() {
        let s = plus();
        let mut a = Annotations::new("simon", "fp");
        let (op, id) = click_node(&s, &a, None, 1, 0.0).unwrap();
        apply(&mut a, op);
        let (op, _) = click_node(&s, &a, Some(id), 3, 0.0).unwrap();
        apply(&mut a, op);
        assert_eq!((a.hyperedges[&id].nodes.clone(), a.hyperedges[&id].edges.clone()), (vec![1, 2, 3], vec![0, 1]));
        assert!(a.hyperedges[&id].parent.is_none());
        assert_eq!(coverage(&s, &a, 0.0), (400.0, 200.0));

        // a crossing hypha starting on the first one's middle node is recorded as its branch,
        // and cannot reuse its edges
        let (op, b) = click_node(&s, &a, None, 2, 0.0).unwrap();
        apply(&mut a, op);
        assert_eq!((a.hyperedges[&b].parent, a.hyperedges[&b].branch_node), (Some(id), Some(2)));
        assert!(click_node(&s, &a, Some(b), 1, 0.0).is_err());
        let (op, _) = click_node(&s, &a, Some(b), 5, 0.0).unwrap();
        apply(&mut a, op);
        assert_eq!(a.hyperedges[&b].edges, [3]);

        let poly = polyline(&s, &a, &a.hyperedges[&id]);
        assert_eq!((poly.first(), poly.last()), (Some(&[0.0, 0.0]), Some(&[200.0, 0.0])));
        let reversed = polyline(&s, &a, &a.hyperedges[&id].reversed());
        assert_eq!(reversed.first(), Some(&[200.0, 0.0]));
    }

    /// Trunk edge 0 = nodes 1 - 2 along x, split at x = 50 by a bridge (added edge) from node
    /// 3, the base of branch edge 1 = nodes 3 - 4. `reversed`: the trunk's arc is stored 2 -> 1.
    fn t(reversed: bool) -> (Store, Annotations, i64, i64) {
        let mut s = Store::default();
        s.node_ids = vec![1, 2, 3, 4];
        s.node_pos = vec![[0.0, 0.0], [120.0, 0.0], [50.0, 10.0], [50.0, 90.0]];
        s.node_t = vec![0.0; 4];
        s.node_index = s.node_ids.iter().enumerate().map(|(i, &n)| (n, i)).collect::<HashMap<_, _>>();
        s.edge_nodes = vec![[1, 2], [3, 4]];
        let (trunk, s_um) = if reversed { ([[120.0, 0.0], [0.0, 0.0]], 70.0) } else { ([[0.0, 0.0], [120.0, 0.0]], 50.0) };
        s.arcs.points = [trunk, [[50.0, 10.0], [50.0, 90.0]]].concat();
        s.arcs.offsets = vec![0, 2, 4];
        s.vertex_t = vec![0.0; 4];
        s.edge_length_um = vec![120.0, 80.0];
        s.edge_t = vec![0.0; 2];
        let mut a = Annotations::new("simon", "fp");
        let (n, bridge) = (SPLIT_NODE_ID_START, a.next_added_id());
        a.edit(Op::AddTJunction(SplitNode { id: n, edge_id: 0, s_um }, AddedEdge { id: bridge, u: 3, v: n }));
        (s, a, n, bridge)
    }

    fn click(s: &Store, a: &mut Annotations, active: Option<i64>, node: i64) -> i64 {
        let (op, id) = click_node(s, a, active, node, 0.0).unwrap();
        apply(a, op);
        id
    }

    #[test]
    fn trace_over_a_split_trunk_and_its_bridged_branch() {
        for reversed in [false, true] {
            let (s, mut a, n, bridge) = t(reversed);
            assert_eq!(pick_node(&s, &a, [51.0, 1.0], 5.0, 0.0), Some(n));
            assert_eq!(pick_node(&s, &a, [1.0, 1.0], 5.0, 0.0), Some(1));
            let id = click(&s, &mut a, None, 1);
            click(&s, &mut a, Some(id), n);
            assert_eq!(heading(&s, &a, &a.hyperedges[&id]), Some([1.0, 0.0]));
            assert_eq!((length(&s, &a, &a.hyperedges[&id]), coverage(&s, &a, 0.0)), (50.0, (200.0, 50.0)));
            click(&s, &mut a, Some(id), 2); // on over the same edge's other piece
            let trunk = a.hyperedges[&id].clone();
            assert_eq!((trunk.nodes.as_slice(), trunk.edges.as_slice()), (&[1, n, 2][..], &[0, 0][..]));
            assert_eq!(length(&s, &a, &trunk), 120.0);
            assert_eq!(polyline(&s, &a, &trunk), [[0.0, 0.0], [50.0, 0.0], [50.0, 0.0], [120.0, 0.0]]);
            assert!(click_node(&s, &a, Some(id), n, 0.0).is_err(), "back over its own piece");

            let b = click(&s, &mut a, None, n);
            click(&s, &mut a, Some(b), 4);
            let branch = &a.hyperedges[&b];
            assert_eq!((branch.parent, branch.branch_node), (Some(id), Some(n)));
            assert_eq!((branch.nodes.as_slice(), branch.edges.as_slice()), (&[n, 3, 4][..], &[bridge, 1][..]));
            assert_eq!(length(&s, &a, branch), 90.0);
        }
    }

    #[test]
    fn a_trunk_traced_before_the_bridge_still_becomes_the_parent() {
        let (s, mut a, n, _) = t(true);
        let whole = ManualHyperedge { nodes: vec![1, 2], edges: vec![0], ..Default::default() };
        a.edit(Op::SetManualHyperedges(vec![(1, Some(whole.clone()))]));
        assert_eq!(length(&s, &a, &whole), 120.0);
        assert!(click_node(&s, &a, Some(1), n, 0.0).is_err(), "the piece is part of the whole edge it has");
        let b = click(&s, &mut a, None, n);
        assert_eq!((a.hyperedges[&b].parent, a.hyperedges[&b].branch_node), (Some(1), Some(n)));
        assert_eq!((a.hyperedges[&1].nodes.clone(), a.hyperedges[&1].edges.clone()), (vec![1, n, 2], vec![0, 0]));
        assert!(a.undo());
        assert_eq!((a.hyperedges.len(), &a.hyperedges[&1]), (1, &whole));
    }

    #[test]
    fn copy_a_pipeline_hyperedge_once() {
        let s = plus();
        let mut a = Annotations::new("simon", "fp");
        a.edit(copy_pipeline(&s, &a, 7).unwrap());
        assert_eq!(a.hyperedges[&1].edges.len(), 2);
        assert!(copy_pipeline(&s, &a, 7).is_err(), "already claimed");
    }
}
