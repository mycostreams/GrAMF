"""Python growth-DAG reference for GrAMF #50 (scored by examples/dag_agreement.rs): S_dag_<store>.csv-shaped files (u, v along growth) in OUT/<config>/.

Configs: stage1 = orient_growth_dag rule, roots as seeds, distance tie-break, nothing else; full = the defaults.
Arc-unit stores: the pieces of each arc are folded back to the arc by length-weighted majority direction.

    cd transport_paper && PYTHONPATH=. .venv/bin/python ../GrAMF/scripts/py_dag_reference.py OUT STORE ...
"""
import sys
from pathlib import Path

sys.path[:0] = ["/Users/simonvanstaalduine/Software_projects/transport_paper/Working_notebooks"]
import networkx as nx
from direction_resolved_flow import build_growth_dag_from_activation
from sthype.utils.store import read_root_nodes
from transport_paper.io.load_data import advance_roots_along_arcs, load_graph_from_stg_store

PLATES = Path.home() / "AMOLF-SHIMIZU Dropbox/DATA/SimonDataBank/paper_plates"
CONFIGS = {
    "stage1": dict(tiebreak="distance", smooth_dates=False, orient_root_edges=False, bridge_connectors=False,
                   flat_runs=False, hints=set()),
    "full": dict(),
}

out = Path(sys.argv[1])
for store in sys.argv[2:]:
    sp = PLATES / store / "stg_store.h5"
    G = load_graph_from_stg_store(sp)
    G.graph["store"] = store
    roots = advance_roots_along_arcs(G, read_root_nodes(sp), 10**9)
    U = nx.Graph(G)
    pieces = G.metadata.get("arc_pieces") if hasattr(G, "metadata") else None
    for name, kw in CONFIGS.items():
        dag = build_growth_dag_from_activation(G, roots, **kw)[0]
        rows = []
        if pieces:
            arcs = {}
            for u, v, d in U.edges(data=True):
                if "arc_edge_id" in d:
                    arcs.setdefault(d["arc_edge_id"], set()).add((u, v))
            import h5py
            with h5py.File(sp) as f:
                ends = f["edges"][()]
            for eid, (a, b) in enumerate(ends):
                chain = pieces.get((int(a), int(b)))
                if chain is None:
                    continue
                w = sum((dag.has_edge(x, y) - dag.has_edge(y, x)) * U.edges[x, y]["length"] for x, y in zip(chain, chain[1:]))
                if w:
                    rows.append((a, b) if w > 0 else (b, a))
        else:
            rows = list(dag.edges())
        d = out / name
        d.mkdir(parents=True, exist_ok=True)
        with open(d / f"S_dag_{store}.csv", "w") as fh:
            fh.write("u,v\n" + "".join(f"{u},{v}\n" for u, v in rows))
        print(store, name, len(rows), "oriented", flush=True)
