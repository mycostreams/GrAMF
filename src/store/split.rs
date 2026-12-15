//! Points along an edge's arc, for T-junction split nodes (DESIGN.md §3).
//!
//! A position along an arc is `s` µm from the arc's first `/arcs_points` vertex: the stored
//! order, the axis `/arc_time_runs` and `/flow_measurements` `s_start_um` use. It is never
//! measured from node1 of `/edges`, because a few percent of arcs run node2 -> node1
//! (mixing the two put amftrack2024's bridge splits at the mirror point, #279).

use super::Store;

/// The point `s` µm along `points` (clamped to its ends).
pub fn point_along(points: &[[f32; 2]], s: f32) -> Option<[f32; 2]> {
    let mut walked = 0.0;
    for w in points.windows(2) {
        let l = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        if walked + l >= s && l > 0.0 {
            let f = ((s - walked) / l).clamp(0.0, 1.0);
            return Some([w[0][0] + f * (w[1][0] - w[0][0]), w[0][1] + f * (w[1][1] - w[0][1])]);
        }
        walked += l;
    }
    if s <= 0.0 { points.first().copied() } else { points.last().copied() }
}

/// True when an arc whose first point is `first` starts at node2 (`n2`) rather than node1.
pub fn starts_at_node2(first: [f32; 2], n1: Option<[f32; 2]>, n2: Option<[f32; 2]>) -> bool {
    let d = |p: Option<[f32; 2]>| p.map_or(f32::INFINITY, |p| (p[0] - first[0]).hypot(p[1] - first[1]));
    d(n2) < d(n1)
}

/// A stretch of a split edge between two consecutive nodes along its arc: `a` at `s_a` and
/// `b` at `s_b` (µm along the arc, `s_a < s_b`). Either end is a store node (an arc end) or a
/// split node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub a: i64,
    pub b: i64,
    pub edge: usize,
    pub s_a: f32,
    pub s_b: f32,
}

impl Store {
    fn arc(&self, e: usize) -> &[[f32; 2]] {
        &self.arcs.points[self.arcs.offsets[e]..self.arcs.offsets[e + 1]]
    }

    /// Arc length of edge `e` (µm, along its polyline).
    pub fn arc_length(&self, e: usize) -> f32 {
        let (o0, o1) = (self.arcs.offsets[e], self.arcs.offsets[e + 1]);
        if o1 > o0 { self.arc_s()[o1 - 1] } else { 0.0 }
    }

    /// The point `s` µm along edge `e`'s arc.
    pub fn point_at_s(&self, e: usize, s: f32) -> Option<[f32; 2]> {
        point_along(self.arc(e), s)
    }

    /// Timepoint at which the arc of `e` has appeared at `s` (arc-unit stores date stretches).
    pub fn t_at_s(&self, e: usize, s: f32) -> f32 {
        let (o0, o1) = (self.arcs.offsets[e], self.arcs.offsets[e + 1]);
        if o1 <= o0 {
            return self.edge_t.get(e).copied().unwrap_or(0.0);
        }
        let arc_s = &self.arc_s()[o0..o1];
        let v = o0 + arc_s.partition_point(|&x| x <= s).saturating_sub(1);
        let next = (v + 1).min(o1 - 1);
        self.vertex_t[v].max(self.vertex_t[next])
    }

    /// Where `at` projects onto edge `e`'s arc: `(s, point)`, `s` in µm along the arc.
    pub fn project_on_arc(&self, e: usize, at: [f32; 2]) -> Option<(f32, [f32; 2])> {
        let arc = self.arc(e);
        let arc_s = &self.arc_s()[self.arcs.offsets[e]..self.arcs.offsets[e + 1]];
        let mut best: Option<(f32, f32, [f32; 2])> = None; // (distance², s, point)
        for (i, w) in arc.windows(2).enumerate() {
            let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
            let l2 = d[0] * d[0] + d[1] * d[1];
            let f = if l2 > 0.0 { (((at[0] - w[0][0]) * d[0] + (at[1] - w[0][1]) * d[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let p = [w[0][0] + f * d[0], w[0][1] + f * d[1]];
            let dist2 = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2);
            if best.is_none_or(|b| dist2 < b.0) {
                best = Some((dist2, arc_s[i] + f * l2.sqrt(), p));
            }
        }
        best.map(|(_, s, p)| (s, p)).or_else(|| arc.first().map(|&p| (0.0, p)))
    }

    /// Edge `e`'s arc from `s0` to `s1` (µm along it; reversed when `s1 < s0`), both ends included.
    pub fn sub_arc(&self, e: usize, s0: f32, s1: f32) -> Vec<[f32; 2]> {
        let (lo, hi) = (s0.min(s1), s0.max(s1));
        let (o0, o1) = (self.arcs.offsets[e], self.arcs.offsets[e + 1]);
        let arc_s = &self.arc_s()[o0..o1];
        let mut out: Vec<[f32; 2]> = self.point_at_s(e, lo).into_iter().collect();
        out.extend((o0..o1).filter(|&v| arc_s[v - o0] > lo && arc_s[v - o0] < hi).map(|v| self.arcs.points[v]));
        out.extend(self.point_at_s(e, hi));
        if s1 < s0 {
            out.reverse();
        }
        out
    }

    /// The `/edges` node the arc of `e` starts at (s = 0) and the one it ends at.
    pub fn arc_end_nodes(&self, e: usize) -> Option<[i64; 2]> {
        let [n1, n2] = *self.edge_nodes.get(e)?;
        Some(if self.arc_reversed(e) { [n2, n1] } else { [n1, n2] })
    }

    /// The stretches a set of split nodes `(id, edge, s)` cut their edges into, in order along
    /// each arc from its start node to its end node.
    pub fn split_pieces(&self, splits: impl IntoIterator<Item = (i64, usize, f32)>) -> Vec<Piece> {
        let mut by_edge: std::collections::BTreeMap<usize, Vec<(f32, i64)>> = Default::default();
        for (id, e, s) in splits {
            if e < self.n_edges() {
                by_edge.entry(e).or_default().push((s, id));
            }
        }
        let mut pieces = vec![];
        for (e, mut cuts) in by_edge {
            let Some([start, end]) = self.arc_end_nodes(e) else { continue };
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut prev = (0.0, start);
            for (s, id) in cuts.into_iter().chain([(self.arc_length(e), end)]) {
                pieces.push(Piece { a: prev.1, b: id, edge: e, s_a: prev.0, s_b: s });
                prev = (s, id);
            }
        }
        pieces
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Arcs;

    /// Edge 0: nodes 1 -> 2 along x (0..100); edge 1: nodes 3 -> 4, but its arc is stored
    /// from node 4 (y = 100) down to node 3 (y = 0).
    fn store() -> Store {
        let mut s = Store {
            arcs: Arcs {
                offsets: vec![0, 3, 5],
                points: vec![[0.0, 0.0], [40.0, 0.0], [100.0, 0.0], [200.0, 100.0], [200.0, 0.0]],
                min: [0.0; 2],
                max: [200.0, 100.0],
            },
            vertex_t: vec![0.0, 0.0, 3.0, 1.0, 1.0],
            node_ids: vec![1, 2, 3, 4],
            node_pos: vec![[0.0, 0.0], [100.0, 0.0], [200.0, 0.0], [200.0, 100.0]],
            edge_nodes: vec![[1, 2], [3, 4]],
            edge_t: vec![0.0, 1.0],
            ..Default::default()
        };
        s.node_index = s.node_ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        s
    }

    #[test]
    fn points_and_projection_follow_the_stored_arc() {
        let s = store();
        assert_eq!(s.arc_length(0), 100.0);
        assert_eq!(s.point_at_s(0, 70.0), Some([70.0, 0.0]));
        let (at, p) = s.project_on_arc(0, [70.0, 8.0]).unwrap();
        assert_eq!((at, p), (70.0, [70.0, 0.0]));
        assert_eq!(s.sub_arc(0, 20.0, 70.0), vec![[20.0, 0.0], [40.0, 0.0], [70.0, 0.0]]);
        assert_eq!(s.sub_arc(0, 70.0, 20.0), vec![[70.0, 0.0], [40.0, 0.0], [20.0, 0.0]]);
        // dated by stretch: the arc past x = 40 appears at t = 3
        assert_eq!(s.t_at_s(0, 10.0), 0.0);
        assert_eq!(s.t_at_s(0, 70.0), 3.0);
    }

    #[test]
    fn reversed_arc_is_measured_from_its_first_point_not_node1() {
        let s = store();
        assert!(s.arc_reversed(1));
        assert_eq!(s.arc_end_nodes(1), Some([4, 3]));
        // 30 µm along the stored arc is 30 µm from node 4 (y = 100), i.e. at y = 70
        assert_eq!(s.point_at_s(1, 30.0), Some([200.0, 70.0]));
        let (at, _) = s.project_on_arc(1, [205.0, 70.0]).unwrap();
        assert!((at - 30.0).abs() < 1e-3, "{at}");
        // the piece from node 4 to the split is the short one
        let pieces = s.split_pieces([(1_000_000_000, 1, 30.0)]);
        assert_eq!(
            pieces,
            vec![
                Piece { a: 4, b: 1_000_000_000, edge: 1, s_a: 0.0, s_b: 30.0 },
                Piece { a: 1_000_000_000, b: 3, edge: 1, s_a: 30.0, s_b: 100.0 },
            ]
        );
    }

    #[test]
    fn several_splits_cut_an_edge_in_order() {
        let s = store();
        let pieces = s.split_pieces([(11, 0, 80.0), (10, 0, 20.0)]);
        let ends: Vec<(i64, i64)> = pieces.iter().map(|p| (p.a, p.b)).collect();
        assert_eq!(ends, [(1, 10), (10, 11), (11, 2)]);
        assert_eq!(pieces[1].s_b - pieces[1].s_a, 60.0);
    }
}
