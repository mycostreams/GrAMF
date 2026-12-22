//! Share of edges GrAMF's growth DAG orients as the Python one does (#50).
//!
//!     cargo run --release --example dag_agreement -- <paper_plates dir> <dag_S dir> [STORE ...]
//!
//! The reference is `<dag_S dir>/S_dag_<STORE>.csv` (u, v oriented along growth, AMF_Transport's
//! `scratch/tree_theory/dag_S/dag_S.py`), which holds the edges dated up to the store's session.
//! On an arc-unit store an arc counts by its longer direction (fold the reference the same way).
//! Roots are the store's `/root_nodes`. Without STORE names, every S_dag CSV in the dir is scored.

use GrAMF::store::{growth_dag, read_store};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (plates, refs) = (Path::new(&args[0]), Path::new(&args[1]));
    let mut stores: Vec<String> = args[2..].to_vec();
    if stores.is_empty() {
        stores = std::fs::read_dir(refs)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.strip_prefix("S_dag_")?.strip_suffix(".csv").map(String::from))
            .collect();
        stores.sort();
    }
    println!("{:<18} {:>8} {:>7} {:>8} {:>10} {:>9}", "store", "rows", "same %", "rev %", "unorient %", "build ms");
    let (mut tot, mut tot_same) = (0usize, 0usize);
    for name in stores {
        let store = read_store(&plates.join(&name).join("stg_store.h5")).unwrap();
        let started = std::time::Instant::now();
        let dag = growth_dag::build(&store, &store.root_nodes);
        let build_ms = started.elapsed().as_millis();
        let dir = dag.edge_dir(&store);
        let text = std::fs::read_to_string(refs.join(format!("S_dag_{name}.csv"))).unwrap();
        let (mut rows, mut same, mut rev, mut none, mut missing) = (0, 0, 0, 0, 0);
        for line in text.lines().skip(1) {
            let mut f = line.split(',');
            let (u, v): (i64, i64) = (f.next().unwrap().parse().unwrap(), f.next().unwrap().parse().unwrap());
            let Some(&e) = store.edge_by_nodes.get(&(u.min(v), u.max(v))) else {
                missing += 1;
                continue;
            };
            rows += 1;
            let forward = store.edge_nodes[e] == [u, v];
            match (dir[e], forward) {
                (0, _) => none += 1,
                (1, true) | (-1, false) => same += 1,
                _ => rev += 1,
            }
        }
        let pct = |x: usize| 100.0 * x as f64 / rows.max(1) as f64;
        println!(
            "{name:<18} {rows:>8} {:>7.2} {:>8.2} {:>10.2} {build_ms:>9}{}",
            pct(same),
            pct(rev),
            pct(none),
            if missing > 0 { format!("  ({missing} rows match no store edge)") } else { String::new() }
        );
        tot += rows;
        tot_same += same;
    }
    println!("{:<18} {tot:>8} {:>7.2}", "all", 100.0 * tot_same as f64 / tot.max(1) as f64);
}
