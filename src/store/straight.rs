//! Straightest-path routing for hand-annotated hyperedges: a hypha keeps its direction
//! through junctions, so a leg costs its length plus a penalty for every turn.

use super::Store;
use std::collections::{BinaryHeap, HashMap};

/// Turn penalty: a 90° turn costs as much as about 160 µm of extra length.
pub const TURN_UM_PER_RAD: f32 = 100.0;
/// The direction at an edge end is measured over this much of its arc.
const TANGENT_UM: f32 = 30.0;

/// An edge the router may use: a pipeline `edge_id` or an added edge's id, its node ids,
/// length, and the unit direction leaving `u` and leaving `v` along it.
#[derive(Clone, Copy, Debug)]
pub struct RouteEdge {
    pub id: i64,
    pub u: i64,
    pub v: i64,
    pub length_um: f32,
    pub dir_u: [f32; 2],
    pub dir_v: [f32; 2],
}

fn unit(d: [f32; 2]) -> [f32; 2] {
    let n = d[0].hypot(d[1]);
    if n > 0.0 { [d[0] / n, d[1] / n] } else { [0.0, 0.0] }
}

/// Unit direction leaving `pts[0]` along the polyline, over its first [`TANGENT_UM`].
fn leaving(pts: &mut dyn Iterator<Item = [f32; 2]>) -> [f32; 2] {
    let Some(start) = pts.next() else { return [0.0, 0.0] };
    let mut last = start;
    let mut walked = 0.0;
    for p in pts {
        walked += (p[0] - last[0]).hypot(p[1] - last[1]);
        last = p;
        if walked >= TANGENT_UM {
            break;
        }
    }
    unit([last[0] - start[0], last[1] - start[1]])
}

/// Angle between two unit directions (radians); 0 when either is unknown.
fn turn(a: [f32; 2], b: [f32; 2]) -> f32 {
    if a == [0.0, 0.0] || b == [0.0, 0.0] {
        return 0.0;
    }
    (a[0] * b[0] + a[1] * b[1]).clamp(-1.0, 1.0).acos()
}

impl RouteEdge {
    /// A straight (added) edge `id` between nodes `u` at `p` and `v` at `q`.
    pub fn straight(id: i64, (u, p): (i64, [f32; 2]), (v, q): (i64, [f32; 2])) -> Self {
        let d = unit([q[0] - p[0], q[1] - p[1]]);
        Self { id, u, v, length_um: (q[0] - p[0]).hypot(q[1] - p[1]), dir_u: d, dir_v: [-d[0], -d[1]] }
    }
}

impl Store {
    /// Pipeline edge `e` as a [`RouteEdge`], its end directions taken from its arc.
    pub fn route_edge(&self, e: usize) -> RouteEdge {
        let [u, v] = self.edge_nodes[e];
        let arc = &self.arcs.points[self.arcs.offsets[e]..self.arcs.offsets[e + 1]];
        let (from_start, from_end) = (leaving(&mut arc.iter().copied()), leaving(&mut arc.iter().rev().copied()));
        let (dir_u, dir_v) = if self.arc_reversed(e) { (from_end, from_start) } else { (from_start, from_end) };
        RouteEdge { id: e as i64, u, v, length_um: self.edge_length_um[e], dir_u, dir_v }
    }

    /// The stretch of pipeline edge `e` from node `u` at `s_u` to node `v` at `s_v` (µm along
    /// the stored arc, either way round) as a [`RouteEdge`] with the edge's own id.
    pub fn route_piece(&self, e: usize, (u, s_u): (i64, f32), (v, s_v): (i64, f32)) -> RouteEdge {
        let arc = self.sub_arc(e, s_u, s_v);
        let (dir_u, dir_v) = (leaving(&mut arc.iter().copied()), leaving(&mut arc.iter().rev().copied()));
        RouteEdge { id: e as i64, u, v, length_um: (s_v - s_u).abs(), dir_u, dir_v }
    }
}

impl Store {
    /// The pipeline edges `edges` as one unbranched chain, from the end that appeared first:
    /// node ids and edge ids. `None` when they branch, loop or are not connected.
    pub fn chain_of(&self, edges: &[usize]) -> Option<(Vec<i64>, Vec<i64>)> {
        let mut at: HashMap<i64, Vec<usize>> = HashMap::new();
        for &e in edges {
            let [u, v] = *self.edge_nodes.get(e)?;
            at.entry(u).or_default().push(e);
            at.entry(v).or_default().push(e);
        }
        if at.values().any(|x| x.len() > 2) {
            return None;
        }
        let t = |n: &i64| self.node_index.get(n).map_or(f32::INFINITY, |&i| self.node_t[i]);
        let start = at.iter().filter(|(_, x)| x.len() == 1).map(|(n, _)| *n).min_by(|a, b| t(a).total_cmp(&t(b)).then(a.cmp(b)))?;
        let (mut nodes, mut ids, mut node, mut via) = (vec![start], vec![], start, usize::MAX);
        while let Some(&e) = at[&node].iter().find(|&&e| e != via) {
            let [u, v] = self.edge_nodes[e];
            node = if u == node { v } else { u };
            via = e;
            nodes.push(node);
            ids.push(e as i64);
        }
        (ids.len() == edges.len()).then_some((nodes, ids))
    }
}

/// Cheapest path from `from` to `to` over `edges`, where a step costs its length plus
/// [`TURN_UM_PER_RAD`] per radian of turning at the node it leaves. `heading` is the travel
/// direction on arrival at `from` (the hyperedge being extended), if any. Returns the node ids
/// (first = `from`) and the edge ids between them.
pub fn straightest(edges: &[RouteEdge], from: i64, to: i64, heading: Option<[f32; 2]>) -> Option<(Vec<i64>, Vec<i64>)> {
    if from == to {
        return None;
    }
    /// (edge index, other node, direction leaving this node, travel direction on arrival)
    type Leg = (usize, i64, [f32; 2], [f32; 2]);
    let mut adj: HashMap<i64, Vec<Leg>> = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        let neg = |d: [f32; 2]| [-d[0], -d[1]];
        adj.entry(e.u).or_default().push((i, e.v, e.dir_u, neg(e.dir_v)));
        adj.entry(e.v).or_default().push((i, e.u, e.dir_v, neg(e.dir_u)));
    }
    // State: arrived at a node over edge index (usize::MAX = the start).
    type State = (i64, usize);
    let start: State = (from, usize::MAX);
    let mut best: HashMap<State, f32> = HashMap::from([(start, 0.0)]);
    let mut prev: HashMap<State, State> = HashMap::new();
    let mut arrival: HashMap<State, [f32; 2]> = HashMap::from([(start, heading.unwrap_or([0.0, 0.0]))]);
    let mut heap = BinaryHeap::from([(std::cmp::Reverse(0u32), start)]);
    while let Some((std::cmp::Reverse(bits), state)) = heap.pop() {
        let cost = f32::from_bits(bits);
        if cost > best[&state] {
            continue;
        }
        let (node, via) = state;
        if node == to {
            let (mut nodes, mut ids, mut s) = (vec![node], vec![], state);
            while let Some(&p) = prev.get(&s) {
                ids.push(edges[s.1].id);
                nodes.push(p.0);
                s = p;
            }
            nodes.reverse();
            ids.reverse();
            return Some((nodes, ids));
        }
        let dir_in = arrival[&state];
        for &(i, next, out, arrive) in adj.get(&node).into_iter().flatten() {
            if i == via {
                continue; // no U-turn back along the same edge
            }
            let c = cost + edges[i].length_um.max(0.0) + TURN_UM_PER_RAD * turn(dir_in, out);
            let s = (next, i);
            if best.get(&s).is_none_or(|&old| c < old) {
                best.insert(s, c);
                prev.insert(s, state);
                arrival.insert(s, arrive);
                heap.push((std::cmp::Reverse(c.to_bits()), s));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: i64, u: i64, v: i64, p: [f32; 2], q: [f32; 2]) -> RouteEdge {
        RouteEdge::straight(id, (u, p), (v, q))
    }

    #[test]
    fn goes_straight_through_a_junction_rather_than_shortest() {
        // A hypha 1 -> 2 -> 3 running east, with a shortcut 2 -> 4 -> 3 that bends twice
        // and is shorter only because 2-3 wiggles (length 140 for a 100 µm gap).
        let (p1, p2, p3, p4) = ([0.0, 0.0], [100.0, 0.0], [200.0, 0.0], [150.0, 40.0]);
        let mut straight = e(11, 2, 3, p2, p3);
        straight.length_um = 140.0;
        let edges = [e(10, 1, 2, p1, p2), straight, e(12, 2, 4, p2, p4), e(13, 4, 3, p4, p3)];
        let (nodes, ids) = straightest(&edges, 1, 3, None).unwrap();
        assert_eq!((nodes, ids), (vec![1, 2, 3], vec![10, 11]));
        // by length alone the bent path (2 x 64 µm) wins
        assert!(2.0 * 40f32.hypot(50.0) < 140.0);
        // arriving at 2 heading east keeps going east
        let (nodes, _) = straightest(&edges, 2, 3, Some([1.0, 0.0])).unwrap();
        assert_eq!(nodes, [2, 3]);
        assert!(straightest(&edges, 1, 1, None).is_none());
        assert!(straightest(&edges[..1], 1, 3, None).is_none());
    }

    #[test]
    fn chain_of_orders_from_the_older_end() {
        let mut s = Store { node_ids: vec![1, 2, 3, 4], ..Default::default() };
        s.node_t = vec![5.0, 3.0, 2.0, 0.0];
        s.node_index = HashMap::from([(1, 0), (2, 1), (3, 2), (4, 3)]);
        s.edge_nodes = vec![[1, 2], [3, 2], [3, 4], [2, 4]];
        assert_eq!(s.chain_of(&[0, 1, 2]), Some((vec![4, 3, 2, 1], vec![2, 1, 0])));
        assert_eq!(s.chain_of(&[0, 1, 3]), None, "branches at node 2");
        assert_eq!(s.chain_of(&[1, 2, 3]), None, "a loop has no end");
        assert_eq!(s.chain_of(&[0, 2]), None, "not connected");
    }

    #[test]
    fn arc_end_directions_follow_edge_order() {
        let mut s = Store { node_ids: vec![1, 2], ..Default::default() };
        s.node_pos = vec![[0.0, 0.0], [100.0, 0.0]];
        s.node_index = HashMap::from([(1, 0), (2, 1)]);
        // arc stored node2 -> node1, bending up near node 2
        s.edge_nodes = vec![[1, 2]];
        s.arcs.points = vec![[100.0, 0.0], [100.0, 40.0], [0.0, 40.0], [0.0, 0.0]];
        s.arcs.offsets = vec![0, 4];
        s.edge_length_um = vec![180.0];
        let r = s.route_edge(0);
        assert_eq!((r.u, r.v), (1, 2));
        assert!((r.dir_u[1] - 1.0).abs() < 1e-6, "{:?}", r.dir_u); // leaving node 1 goes up
        assert!((r.dir_v[1] - 1.0).abs() < 1e-6, "{:?}", r.dir_v);
    }
}
