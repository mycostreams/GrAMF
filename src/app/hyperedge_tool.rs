//! The Hyperedge tool: hand-annotated hyperedges built by clicking nodes along a hypha, routed
//! along the straightest path; their geometry, and how much of the network they cover.

use crate::annotations::{ADDED_EDGE_ID_START, Annotations, ManualHyperedge, Op};
use crate::store::{RouteEdge, Store};

/// Edges the tool may route over at timepoint `t`: appeared, not excluded or a duplicate, and
/// not already in another of the author's hyperedges (`active` may reuse its own).
pub fn usable_edges(store: &Store, a: &Annotations, t: f32, active: Option<i64>) -> Vec<RouteEdge> {
    let owner = a.hyperedge_owner();
    let free = |id: i64| owner.get(&id).is_none_or(|&h| Some(h) == active);
    let appeared = |n: &i64| store.node_index.get(n).is_some_and(|&i| store.node_t[i] <= t);
    let pipeline = (0..store.n_edges().min(store.edge_nodes.len()))
        .filter(|&e| store.edge_t[e] <= t && !a.excluded.contains(&e) && !a.duplicate_of.contains_key(&e) && free(e as i64))
        .map(|e| store.route_edge(e));
    let added = a
        .added
        .iter()
        .filter(|x| free(x.id) && appeared(&x.u) && appeared(&x.v))
        .filter_map(|x| store.straight_route_edge(x.id, x.u, x.v));
    pipeline.chain(added).collect()
}

/// [`RouteEdge`] for an edge id of a hyperedge (pipeline or added).
fn route_edge(store: &Store, a: &Annotations, id: i64) -> Option<RouteEdge> {
    if id >= ADDED_EDGE_ID_START {
        let x = a.added.iter().find(|x| x.id == id)?;
        store.straight_route_edge(x.id, x.u, x.v)
    } else {
        ((id as usize) < store.edge_nodes.len()).then(|| store.route_edge(id as usize))
    }
}

/// Travel direction on arrival at the tip of `h`.
fn heading(store: &Store, a: &Annotations, h: &ManualHyperedge) -> Option<[f32; 2]> {
    let e = route_edge(store, a, *h.edges.last()?)?;
    let d = if h.tip() == Some(e.v) { e.dir_v } else { e.dir_u };
    Some([-d[0], -d[1]])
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
            if ids.iter().any(|e| h.edges.contains(e)) {
                return Err("that path runs back over this hyperedge".into());
            }
            Ok((Some(Op::SetManualHyperedges(vec![(id, Some(h.extended(&nodes, &ids)))])), id))
        }
        None => {
            let id = a.next_hyperedge_id();
            let parent = a.hyperedge_through(node);
            let h = ManualHyperedge { parent, branch_node: parent.map(|_| node), ..ManualHyperedge::starting_at(node) };
            Ok((Some(Op::SetManualHyperedges(vec![(id, Some(h))])), id))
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

/// Each edge of `h` with its geometry walked from base to tip (added edges straight) and the
/// timepoint it appears at.
pub fn pieces(store: &Store, h: &ManualHyperedge) -> Vec<(f32, Vec<[f32; 2]>)> {
    let node = |n: i64| store.node_index.get(&n).map(|&i| (store.node_pos[i], store.node_t[i]));
    let mut out = vec![];
    for (i, &e) in h.edges.iter().enumerate() {
        let (Some(&from), Some(&to)) = (h.nodes.get(i), h.nodes.get(i + 1)) else { break };
        if e < ADDED_EDGE_ID_START && (e as usize) < store.n_edges().min(store.edge_nodes.len()) {
            let e = e as usize;
            let arc = &store.arcs.points[store.arcs.offsets[e]..store.arcs.offsets[e + 1]];
            // the arc runs node1 -> node2 unless reversed; walk it toward `to`
            let forward = (to == store.edge_nodes[e][1]) != store.arc_reversed(e);
            let pts = if forward { arc.to_vec() } else { arc.iter().rev().copied().collect() };
            out.push((store.edge_t[e], pts));
        } else if let (Some((p, tp)), Some((q, tq))) = (node(from), node(to)) {
            out.push((tp.max(tq), vec![p, q]));
        }
    }
    out
}

/// The polyline of `h`, base to tip.
pub fn polyline(store: &Store, h: &ManualHyperedge) -> Vec<[f32; 2]> {
    pieces(store, h).into_iter().flat_map(|(_, p)| p).collect()
}

/// Length (µm) of an edge id of a hyperedge.
pub fn edge_length(store: &Store, a: &Annotations, id: i64) -> f32 {
    if id >= ADDED_EDGE_ID_START {
        route_edge(store, a, id).map_or(0.0, |e| e.length_um)
    } else {
        store.edge_length_um.get(id as usize).copied().unwrap_or(0.0)
    }
}

/// Pipeline length that has appeared by `t` and is not flagged, and the part of it in the
/// author's hyperedges (µm).
pub fn coverage(store: &Store, a: &Annotations, t: f32) -> (f32, f32) {
    let owner = a.hyperedge_owner();
    let (mut total, mut assigned) = (0.0, 0.0);
    for e in (0..store.n_edges()).filter(|&e| store.edge_t[e] <= t && !a.excluded.contains(&e) && !a.duplicate_of.contains_key(&e)) {
        total += store.edge_length_um[e];
        if owner.contains_key(&(e as i64)) {
            assigned += store.edge_length_um[e];
        }
    }
    (total, assigned)
}

#[cfg(test)]
mod tests {
    use super::*;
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

        let poly = polyline(&s, &a.hyperedges[&id]);
        assert_eq!((poly.first(), poly.last()), (Some(&[0.0, 0.0]), Some(&[200.0, 0.0])));
        let reversed = polyline(&s, &a.hyperedges[&id].reversed());
        assert_eq!(reversed.first(), Some(&[200.0, 0.0]));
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
