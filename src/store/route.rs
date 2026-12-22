//! Routing over the STG: shortest node paths through waypoints, and their geometry.

use super::Store;
use std::collections::HashMap;

/// Dijkstra between two node ids; the path as node ids, `None` if unreachable.
pub(super) fn dijkstra(adjacency: &HashMap<i64, Vec<(i64, f32)>>, from: i64, to: i64) -> Option<Vec<i64>> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    // Non-negative f32 compare like their bit patterns, so they can key the heap.
    let key = |d: f32| Reverse(d.to_bits());
    let mut dist: HashMap<i64, f32> = HashMap::from([(from, 0.0)]);
    let mut prev: HashMap<i64, i64> = HashMap::new();
    let mut heap = BinaryHeap::from([(key(0.0), from)]);
    while let Some((Reverse(bits), node)) = heap.pop() {
        let d = f32::from_bits(bits);
        if node == to {
            let mut path = vec![to];
            while let Some(&p) = prev.get(path.last()?) {
                path.push(p);
            }
            path.reverse();
            return Some(path);
        }
        if d > dist[&node] {
            continue;
        }
        for &(next, len) in adjacency.get(&node).into_iter().flatten() {
            let nd = d + len.max(0.0);
            if dist.get(&next).is_none_or(|&old| nd < old) {
                dist.insert(next, nd);
                prev.insert(next, node);
                heap.push((key(nd), next));
            }
        }
    }
    None
}

impl Store {
    /// Shortest path (by arc length) through every waypoint in turn, over the STG plus
    /// `extra` edges (`(u, v, length_um)`, e.g. added edges), as node ids. `None` when some
    /// leg has no path.
    pub fn route(&self, waypoints: &[i64], extra: &[(i64, i64, f32)]) -> Option<Vec<i64>> {
        let mut adjacency: HashMap<i64, Vec<(i64, f32)>> = HashMap::new();
        let edges = self.edge_nodes.iter().enumerate().map(|(e, &[u, v])| (u, v, self.edge_length_um[e]));
        for (u, v, len) in edges.chain(extra.iter().copied()) {
            adjacency.entry(u).or_default().push((v, len));
            adjacency.entry(v).or_default().push((u, len));
        }
        let mut path = vec![*waypoints.first()?];
        for leg in waypoints.windows(2) {
            let piece = dijkstra(&adjacency, leg[0], leg[1])?;
            path.extend(&piece[1..]);
        }
        Some(path)
    }

    /// Geometry of a node path: each step follows its edge's arc, or the stretch of a split
    /// edge's arc when it is one of `pieces` (straight when the step is an added edge or unknown).
    pub fn path_polyline(&self, nodes: &[i64], pieces: &[super::Piece]) -> Vec<[f32; 2]> {
        // a store node, or a split node: its point on the arc it splits
        let pos = |id: &i64| {
            self.node_index.get(id).map(|&n| self.node_pos[n]).or_else(|| {
                let (p, s) = pieces.iter().find_map(|p| {
                    if p.a == *id {
                        Some((p, p.s_a))
                    } else if p.b == *id {
                        Some((p, p.s_b))
                    } else {
                        None
                    }
                })?;
                self.point_at_s(p.edge, s)
            })
        };
        let mut out: Vec<[f32; 2]> = nodes.first().and_then(pos).into_iter().collect();
        for step in nodes.windows(2) {
            let (a, b) = (step[0], step[1]);
            if let Some(p) = pieces.iter().find(|p| (p.a, p.b) == (a, b) || (p.b, p.a) == (a, b)) {
                let (s0, s1) = if p.a == a { (p.s_a, p.s_b) } else { (p.s_b, p.s_a) };
                let arc = self.sub_arc(p.edge, s0, s1);
                out.extend(arc.into_iter().skip(1));
                continue;
            }
            match self.edge_by_nodes.get(&(a.min(b), a.max(b))) {
                Some(&e) => {
                    let arc = &self.arcs.points[self.arcs.offsets[e]..self.arcs.offsets[e + 1]];
                    // the arc's stored order, not /edges' node order, says which end is first
                    if self.arc_end_nodes(e).is_some_and(|[start, _]| start == a) {
                        out.extend(arc.iter().skip(1));
                    } else {
                        out.extend(arc.iter().rev().skip(1));
                    }
                }
                None => out.extend(pos(&b)),
            }
        }
        out
    }
}
