//! The growth DAG: every dated piece of the network oriented from the end it grew from to the
//! end it grew towards.
//!
//! A piece is a whole edge on an anchor-seg store, and a stretch of one date along an arc on an
//! arc-unit store (cut where `/arc_time_runs` changes date, as transport_paper's
//! `load_graph_from_stg_store` cuts it), so one arc can hold two growth fronts.
//!
//! Stage 1 of the port of transport_paper's `build_growth_dag_from_activation`
//! (`Working_notebooks/direction_resolved_flow.py`), i.e. STHype's `orient_growth_dag` rule
//! with `tiebreak="distance"` and no extras: each piece's parent is the adjacent piece with the
//! lowest `(date, depth)` below its own, where the date is its first appearance and the depth
//! the network distance (µm) from the seeds. The piece then runs away from the node it shares
//! with its parent. Pieces with no lower neighbour stay unoriented. Seeds are the pieces
//! touching an annotated root; a connected part with no root is seeded at its earliest piece
//! (among equals the one nearest a root in a straight line, then the lower node ids).
//!
//! Not yet ported (stage 2): flat runs oriented as one unit, smoothed dates, bridged
//! connectors, root pieces oriented outward, the growth-distance tie-break, motor hints.

use super::Store;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};

/// A dated stretch of edge `edge`'s arc, `s[0] < s[1]` µm from the arc's first point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DagPiece {
    pub edge: usize,
    pub s: [f32; 2],
    pub date: f32,
    pub length: f32,
}

pub struct GrowthDag {
    pub pieces: Vec<DagPiece>,
    /// Per piece: `1` grew towards increasing `s`, `-1` towards decreasing `s`, `0` unoriented.
    pub along_s: Vec<i8>,
    /// Per piece: its arc vertices (`/arcs_points` rows, in `s` order), for drawing.
    pub vertices: Vec<std::ops::Range<usize>>,
    /// Per piece: bounding box `[min x, min y, max x, max y]` (µm).
    pub bbox: Vec<[f32; 4]>,
}

impl GrowthDag {
    /// Per edge, in `/edges` node order: `1` grew node1 -> node2, `-1` the other way, `0`
    /// unoriented. On an arc holding opposed pieces, the longer direction wins.
    pub fn edge_dir(&self, store: &Store) -> Vec<i8> {
        let mut w = vec![0.0f32; store.n_edges()];
        for (p, &d) in self.pieces.iter().zip(&self.along_s) {
            w[p.edge] += d as f32 * p.length;
        }
        w.iter()
            .enumerate()
            .map(|(e, &x)| {
                let s = if x > 0.0 {
                    1
                } else if x < 0.0 {
                    -1
                } else {
                    0
                };
                if store.arc_reversed(e) { -s } else { s }
            })
            .collect()
    }

    /// Per arc vertex: the direction of growth there, as the screen angle (radians, 0 = +x,
    /// increasing towards +y) of the arc from [`DIRECTION_WINDOW_UM`] behind it to as far ahead,
    /// within its piece; NaN on unoriented pieces. A vertex at a cut takes the later piece.
    pub fn vertex_direction(&self, store: &Store) -> Vec<f32> {
        let (pts, arc_s) = (&store.arcs.points, store.arc_s());
        let mut out = vec![f32::NAN; pts.len()];
        for (r, &d) in self.vertices.iter().zip(&self.along_s) {
            if d == 0 || r.len() < 2 {
                continue;
            }
            let (mut lo, mut hi) = (r.start, r.start);
            for v in r.clone() {
                while arc_s[lo] < arc_s[v] - DIRECTION_WINDOW_UM {
                    lo += 1;
                }
                while hi + 1 < r.end && arc_s[hi + 1] <= arc_s[v] + DIRECTION_WINDOW_UM {
                    hi += 1;
                }
                // a window inside one long segment: take that segment
                let (a, b) = if lo < hi {
                    (lo, hi)
                } else if v + 1 < r.end {
                    (v, v + 1)
                } else {
                    (v - 1, v)
                };
                let (dx, dy) = (pts[b][0] - pts[a][0], pts[b][1] - pts[a][1]);
                out[v] = if d > 0 { dy.atan2(dx) } else { (-dy).atan2(-dx) };
            }
        }
        out
    }
}

/// Half-length (µm) of the stretch of arc a vertex's growth direction is read over.
pub const DIRECTION_WINDOW_UM: f32 = 15.0;

/// The base growth DAG of `store` from its dates and the annotated `roots` (node ids).
pub fn build(store: &Store, roots: &[i64]) -> GrowthDag {
    // Pieces and their end nodes: store node rows, then one new node per cut.
    let arc_s = store.arc_s();
    let mut ids = store.node_ids.clone();
    let mut pos = store.node_pos.clone();
    let mut next_id = ids.iter().copied().max().unwrap_or(-1) + 1;
    let (mut pieces, mut ends, mut vertices) = (vec![], vec![], vec![]);
    for e in 0..store.n_edges() {
        let [n1, n2] = store.edge_nodes[e];
        let (Some(&r1), Some(&r2)) = (store.node_index.get(&n1), store.node_index.get(&n2)) else { continue };
        if r1 == r2 {
            continue;
        }
        let (first, last) = if store.arc_reversed(e) { (r2, r1) } else { (r1, r2) };
        let (o0, o1) = (store.arcs.offsets[e], store.arcs.offsets[e + 1]);
        if o1 == o0 {
            pieces.push(DagPiece { edge: e, s: [0.0, 0.0], date: store.edge_t[e], length: store.edge_length_um[e] });
            vertices.push(o0..o0);
            ends.push([first, last]);
            continue;
        }
        let t = &store.vertex_t[o0..o1];
        // a cut at every interior vertex where the date changes (none on anchor-seg stores)
        let cuts: Vec<usize> = (1..t.len().saturating_sub(1)).filter(|&i| t[i] != t[i - 1]).collect();
        let bounds: Vec<usize> = std::iter::once(0).chain(cuts.iter().copied()).chain([t.len() - 1]).collect();
        let mut tail = first;
        for (k, w) in bounds.windows(2).enumerate() {
            let head = if k + 2 == bounds.len() {
                last
            } else {
                ids.push(next_id);
                pos.push(store.arcs.points[o0 + w[1]]);
                next_id += 1;
                ids.len() - 1
            };
            let s = [arc_s[o0 + w[0]], arc_s[o0 + w[1]]];
            let length = if cuts.is_empty() { store.edge_length_um[e] } else { s[1] - s[0] };
            pieces.push(DagPiece { edge: e, s, date: t[w[0]], length });
            vertices.push(o0 + w[0]..o0 + w[1] + 1);
            ends.push([tail, head]);
            tail = head;
        }
    }
    let root_rows: HashSet<usize> = roots.iter().filter_map(|r| store.node_index.get(r).copied()).collect();
    let along_s = orient(&ends, &pieces, &ids, &pos, &root_rows);
    let bbox = vertices
        .iter()
        .map(|r| {
            store.arcs.points[r.clone()].iter().fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |b, p| {
                [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]
            })
        })
        .collect();
    GrowthDag { pieces, along_s, vertices, bbox }
}

/// The stage-1 rule on pieces `ends` (node rows, `[at s0, at s1]`); see the module doc.
fn orient(ends: &[[usize; 2]], pieces: &[DagPiece], ids: &[i64], pos: &[[f32; 2]], root_rows: &HashSet<usize>) -> Vec<i8> {
    let n_nodes = ids.len();
    let mut incident = vec![vec![]; n_nodes];
    for (p, &[a, b]) in ends.iter().enumerate() {
        incident[a].push(p);
        incident[b].push(p);
    }
    let other = |p: usize, n: usize| if ends[p][0] == n { ends[p][1] } else { ends[p][0] };
    // Python's edge key: the node pair ordered as strings, compared as ints on exact ties.
    let key = |p: usize| {
        let [u, v] = ends[p].map(|n| ids[n]);
        if u.to_string() <= v.to_string() { (u, v) } else { (v, u) }
    };
    let date = |p: usize| pieces[p].date;

    // Seeds: pieces at a root; each rootless connected part adds its earliest piece.
    let mut seeds: Vec<usize> = (0..ends.len()).filter(|&p| ends[p].iter().any(|n| root_rows.contains(n))).collect();
    let near_root = |n: usize| {
        let q = pos[n];
        root_rows.iter().map(|&r| ((pos[r][0] - q[0]) as f64).hypot((pos[r][1] - q[1]) as f64)).reduce(f64::min).unwrap_or(0.0) // no roots at all: no tie-break
    };
    let mut seen = vec![false; n_nodes];
    for start in 0..n_nodes {
        if seen[start] || incident[start].is_empty() {
            continue;
        }
        let (mut stack, mut part, mut has_root) = (vec![start], vec![], false);
        seen[start] = true;
        while let Some(n) = stack.pop() {
            has_root |= root_rows.contains(&n);
            for &p in &incident[n] {
                part.push(p);
                let m = other(p, n);
                if !seen[m] {
                    seen[m] = true;
                    stack.push(m);
                }
            }
        }
        if !has_root {
            let rank = |p: usize| (date(p), near_root(ends[p][0]).min(near_root(ends[p][1])), key(p));
            let first = part.into_iter().min_by(|&x, &y| rank(x).partial_cmp(&rank(y)).unwrap_or(Ordering::Equal));
            seeds.extend(first);
        }
    }

    // Depth: network distance (µm) from the seeds' nodes, per piece the nearer of its ends.
    let mut dist = vec![f64::INFINITY; n_nodes];
    let mut heap = BinaryHeap::new();
    for &s in &seeds {
        for n in ends[s] {
            dist[n] = 0.0;
            heap.push(Near(0.0, n));
        }
    }
    while let Some(Near(d, n)) = heap.pop() {
        if d > dist[n] {
            continue;
        }
        for &p in &incident[n] {
            let (m, dm) = (other(p, n), d + pieces[p].length as f64);
            if dm < dist[m] {
                dist[m] = dm;
                heap.push(Near(dm, m));
            }
        }
    }
    let depth = |p: usize| dist[ends[p][0]].min(dist[ends[p][1]]);

    (0..ends.len())
        .map(|p| {
            let [a, b] = ends[p];
            let here = (date(p), depth(p));
            let parent = incident[a]
                .iter()
                .chain(&incident[b])
                .copied()
                .filter(|&q| q != p && (date(q), depth(q)) < here)
                .min_by(|&x, &y| (date(x), depth(x), key(x)).partial_cmp(&(date(y), depth(y), key(y))).unwrap_or(Ordering::Equal));
            let Some(q) = parent else { return 0 };
            match (ends[q].contains(&a), ends[q].contains(&b)) {
                (true, false) => 1,
                (false, true) => -1,
                _ => 0, // a parallel piece: both ends shared
            }
        })
        .collect()
}

/// Min-heap entry for Dijkstra: (distance, node row).
#[derive(PartialEq)]
struct Near(f64, usize);
impl Eq for Near {}
impl PartialOrd for Near {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Near {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Arcs;

    /// A store from `(u, v, vertex dates, length)` edges: node `id` at x = id, each arc a
    /// straight line from u to v with one vertex per date, evenly spaced.
    fn store(edges: &[(i64, i64, &[f32])]) -> Store {
        let mut s = Store::default();
        let mut ids: Vec<i64> = edges.iter().flat_map(|e| [e.0, e.1]).collect();
        ids.sort();
        ids.dedup();
        s.node_index = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        s.node_pos = ids.iter().map(|&id| [id as f32, 0.0]).collect();
        s.node_ids = ids;
        let mut arcs = Arcs { offsets: vec![0], ..Default::default() };
        for &(u, v, t) in edges {
            let n = t.len() as f32 - 1.0;
            for (i, &ti) in t.iter().enumerate() {
                arcs.points.push([u as f32 + (v - u) as f32 * i as f32 / n, 0.0]);
                s.vertex_t.push(ti);
            }
            arcs.offsets.push(arcs.points.len());
            s.edge_nodes.push([u, v]);
            s.edge_t.push(t.iter().copied().fold(f32::INFINITY, f32::min));
            s.edge_length_um.push((v - u).abs() as f32);
        }
        s.arcs = arcs;
        s
    }

    #[test]
    fn dates_lead_and_distance_breaks_flats() {
        // root 0; 0-1 (t0), 1-2 stored backwards (t1), a flat 2-3-4 (t2) and a branch 1-5 (t1)
        let s = store(&[(0, 1, &[0., 0.]), (2, 1, &[1., 1.]), (2, 3, &[2., 2.]), (3, 4, &[2., 2.]), (1, 5, &[1., 1.])]);
        let dag = build(&s, &[0]);
        // 0-1 has no lower neighbour: unoriented in stage 1 (orient_root_edges is stage 2)
        assert_eq!(dag.edge_dir(&s), [0, -1, 1, 1, 1]);
    }

    #[test]
    fn rootless_part_grows_from_its_earliest_edge() {
        let s = store(&[(0, 1, &[0., 0.]), (10, 11, &[3., 3.]), (11, 12, &[1., 1.]), (12, 13, &[2., 2.])]);
        // 11-12 is the part's seed (unoriented: nothing lower); 10-11 and 12-13 grow from it
        assert_eq!(build(&s, &[0]).edge_dir(&s)[1..], [-1, 0, 1]);
    }

    #[test]
    fn an_arc_with_two_fronts_is_cut_into_pieces() {
        // root 0 on 0-1; arc 1-9 dated 1 at both ends and 3 in the middle; arc 9-10 dated 0 from root 10
        let s = store(&[(0, 1, &[0., 0.]), (1, 9, &[1., 1., 3., 3., 1., 1.]), (10, 9, &[0., 0.])]);
        let dag = build(&s, &[0, 10]);
        let arc: Vec<(f32, i8)> = dag.pieces.iter().zip(&dag.along_s).filter(|(p, _)| p.edge == 1).map(|(p, &d)| (p.date, d)).collect();
        // grows in from both ends; the middle (date 3) grows from the piece nearer a seed
        assert_eq!(arc.len(), 3);
        assert_eq!((arc[0], arc[2]), ((1.0, 1), (1.0, -1)));
        // vertices 2..8 are arc 1-9 (along +x): grows +x from node 1, -x from node 9
        let dir = dag.vertex_direction(&s);
        assert_eq!((dir[2].cos(), dir[7].cos()), (1.0, -1.0));
        assert!(dir[0].is_nan()); // 0-1 is unoriented
    }
}
