//! Membrane area grown beyond each edge in the growth DAG (`S_dag`, and the routed `S_e`, µm²),
//! from the sidecar CSV that transport_paper's `dag_S.py` writes (`S_dag_<store>.csv`), placed
//! next to the store. Read-only, and never from the store itself.

use std::collections::HashMap;
use std::path::Path;

/// The sidecar next to `store_path`: `S_dag.csv`, else `S_dag_<store folder name>.csv`.
/// Per edge row `[S_dag, S_e]`, NaN where the sidecar has no value; None without a sidecar
/// (or an unreadable one, which is logged).
pub fn read_s_sidecar(store_path: &Path, edge_by_nodes: &HashMap<(i64, i64), usize>, n_edges: usize) -> Option<Vec<[f32; 2]>> {
    let dir = store_path.parent()?;
    let named = format!("S_dag_{}.csv", dir.file_name()?.to_string_lossy());
    let path = [dir.join("S_dag.csv"), dir.join(named)].into_iter().find(|p| p.is_file())?;
    let parsed = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|text| parse_s_csv(&text, edge_by_nodes, n_edges));
    match parsed {
        Ok((s, unmatched)) => {
            if unmatched > 0 {
                log::warn!("{}: {unmatched} rows match no store edge", path.display());
            }
            Some(s)
        }
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            None
        }
    }
}

/// Columns `u`, `v` (store node ids, either order), `S_dag` and optionally `S_e`.
/// Returns the per-edge table and the number of rows matching no edge.
fn parse_s_csv(text: &str, edge_by_nodes: &HashMap<(i64, i64), usize>, n_edges: usize) -> Result<(Vec<[f32; 2]>, usize), String> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().ok_or("empty file")?.split(',').map(str::trim).collect();
    let col = |name: &str| header.iter().position(|h| *h == name);
    let (u, v, s) = match (col("u"), col("v"), col("S_dag")) {
        (Some(u), Some(v), Some(s)) => (u, v, s),
        _ => return Err("needs columns u, v and S_dag".into()),
    };
    let se = col("S_e");
    let mut out = vec![[f32::NAN; 2]; n_edges];
    let mut unmatched = 0;
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split(',').collect();
        let id = |i: usize| f.get(i).and_then(|x| x.trim().parse::<f64>().ok()).map(|x| x as i64);
        let val = |i: usize| f.get(i).and_then(|x| x.trim().parse::<f32>().ok()).unwrap_or(f32::NAN);
        let (Some(a), Some(b)) = (id(u), id(v)) else { return Err(format!("bad row: {line}")) };
        match edge_by_nodes.get(&(a.min(b), a.max(b))) {
            Some(&e) => out[e] = [val(s), se.map_or(f32::NAN, val)],
            None => unmatched += 1,
        }
    }
    Ok((out, unmatched))
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_by_unordered_node_pair() {
        let edges = [((1, 2), 0), ((2, 5), 1), ((3, 4), 2)].into_iter().collect();
        let csv = "u,v,act,S_dag,S_e\n2,1,9,100.5,\n5,2,3,2e5,7.0\n9,8,1,1,1\n";
        let (s, unmatched) = super::parse_s_csv(csv, &edges, 3).unwrap();
        assert_eq!(s[0][0], 100.5);
        assert!(s[0][1].is_nan());
        assert_eq!(s[1], [2e5, 7.0]);
        assert!(s[2][0].is_nan());
        assert_eq!(unmatched, 1);
        assert!(super::parse_s_csv("a,b\n", &edges, 3).is_err());
    }
}
