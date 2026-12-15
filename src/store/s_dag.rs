//! Per-edge growth-DAG metrics from sidecar CSVs that AMF_Transport's `scratch/tree_theory/dag_S/`
//! scripts write next to a store, read-only and never from the store itself:
//! - `S_dag_<store>.csv` (`dag_S.py`): membrane area grown beyond each edge (`S_dag`) and the
//!   routed `S_e`, µm².
//! - `Lmax_<store>.csv` (`dag_Lmax.py`): half the edge plus the longest growth-DAG path beyond it
//!   (`L_max`), and the same to a growing apical tip only (`L_max_apical`), µm.

use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Node pairs, lower id first.
pub type NodePairs = HashSet<(i64, i64)>;

/// `S_dag.csv`, else `S_dag_<store folder name>.csv`: per edge `[S_dag, S_e]`, and the rows that
/// are no store edge (the added edges S was computed with).
pub fn read_s_sidecar(store_path: &Path, edge_by_nodes: &HashMap<(i64, i64), usize>, n_edges: usize) -> Option<(Vec<[f32; 2]>, NodePairs)> {
    read_sidecar(store_path, "S_dag", ["S_dag", "S_e"], edge_by_nodes, n_edges)
}

/// `Lmax.csv`, else `Lmax_<store folder name>.csv`: per edge `[L_max, L_max_apical]`. An edge with
/// no growing tip beyond it has `L_max_apical` = -inf in the file, read as NaN here.
pub fn read_lmax_sidecar(store_path: &Path, edge_by_nodes: &HashMap<(i64, i64), usize>, n_edges: usize) -> Option<Vec<[f32; 2]>> {
    read_sidecar(store_path, "Lmax", ["L_max", "L_max_apical"], edge_by_nodes, n_edges).map(|(l, _)| l)
}

/// The sidecar `<stem>.csv` or `<stem>_<store folder name>.csv` next to `store_path`, columns
/// `cols[0]` (required) and `cols[1]` (optional). NaN where the file has no value; None without a
/// sidecar (or an unreadable one, which is logged).
fn read_sidecar(
    store_path: &Path,
    stem: &str,
    cols: [&str; 2],
    edge_by_nodes: &HashMap<(i64, i64), usize>,
    n_edges: usize,
) -> Option<(Vec<[f32; 2]>, NodePairs)> {
    let dir = store_path.parent()?;
    let named = format!("{stem}_{}.csv", dir.file_name()?.to_string_lossy());
    let path = [dir.join(format!("{stem}.csv")), dir.join(named)].into_iter().find(|p| p.is_file())?;
    let parsed = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|text| parse_edge_csv(&text, cols, edge_by_nodes, n_edges));
    match parsed {
        Ok((s, others)) => {
            if !others.is_empty() {
                log::info!("{}: {} rows are no store edge (added edges)", path.display(), others.len());
            }
            Some((s, others))
        }
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            None
        }
    }
}

/// Columns `u`, `v` (store node ids, either order), `cols[0]` and optionally `cols[1]`.
/// Returns the per-edge table (non-finite values as NaN) and the node pairs of the rows matching
/// no edge.
fn parse_edge_csv(
    text: &str,
    cols: [&str; 2],
    edge_by_nodes: &HashMap<(i64, i64), usize>,
    n_edges: usize,
) -> Result<(Vec<[f32; 2]>, NodePairs), String> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().ok_or("empty file")?.split(',').map(str::trim).collect();
    let col = |name: &str| header.iter().position(|h| *h == name);
    let (u, v, a) = match (col("u"), col("v"), col(cols[0])) {
        (Some(u), Some(v), Some(a)) => (u, v, a),
        _ => return Err(format!("needs columns u, v and {}", cols[0])),
    };
    let b = col(cols[1]);
    let mut out = vec![[f32::NAN; 2]; n_edges];
    let mut others = NodePairs::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split(',').collect();
        let id = |i: usize| f.get(i).and_then(|x| x.trim().parse::<f64>().ok()).map(|x| x as i64);
        let val = |i: usize| match f.get(i).and_then(|x| x.trim().parse::<f32>().ok()) {
            Some(x) if x.is_finite() => x,
            _ => f32::NAN,
        };
        let (Some(p), Some(q)) = (id(u), id(v)) else { return Err(format!("bad row: {line}")) };
        match edge_by_nodes.get(&(p.min(q), p.max(q))) {
            Some(&e) => out[e] = [val(a), b.map_or(f32::NAN, val)],
            None => {
                others.insert((p.min(q), p.max(q)));
            }
        }
    }
    Ok((out, others))
}

/// How many of `added` (node pairs of the user's added edges) S was computed without.
pub fn added_without_s(in_s: &NodePairs, added: impl IntoIterator<Item = (i64, i64)>) -> usize {
    added.into_iter().filter(|&(u, v)| !in_s.contains(&(u.min(v), u.max(v)))).count()
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_by_unordered_node_pair() {
        let edges = [((1, 2), 0), ((2, 5), 1), ((3, 4), 2)].into_iter().collect();
        let csv = "u,v,act,S_dag,S_e\n2,1,9,100.5,\n5,2,3,2e5,7.0\n9,8,1,1,1\n";
        let (s, unmatched) = super::parse_edge_csv(csv, ["S_dag", "S_e"], &edges, 3).unwrap();
        assert_eq!(s[0][0], 100.5);
        assert!(s[0][1].is_nan());
        assert_eq!(s[1], [2e5, 7.0]);
        assert!(s[2][0].is_nan());
        assert_eq!(unmatched, [(8, 9)].into());
        // 9-8 is in the sidecar either way round; 1-7 was added since
        assert_eq!(super::added_without_s(&unmatched, [(8, 9), (9, 8), (7, 1)]), 1);
        assert!(super::parse_edge_csv("a,b\n", ["S_dag", "S_e"], &edges, 3).is_err());
    }

    #[test]
    fn lmax_minus_inf_is_missing() {
        let edges = [((6, 27547), 0), ((27547, 27548), 1)].into_iter().collect();
        let csv = "u,v,L_max,L_max_apical\n6,27547,933.7,-inf\n27548,27547,899.4,120.5\n";
        let (l, unmatched) = super::parse_edge_csv(csv, ["L_max", "L_max_apical"], &edges, 2).unwrap();
        assert!(unmatched.is_empty());
        assert_eq!(l[0][0], 933.7);
        assert!(l[0][1].is_nan());
        assert_eq!(l[1], [899.4, 120.5]);
    }
}
