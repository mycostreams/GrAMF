# Handover — native growth DAG (#56): stage 1 and the direction layer
**State: #50 stage 1 and #52 done on `feat/growth-dag` (PR open, not merged); #51 hand corrections next; nothing uncommitted.**

## 1. What is done
- PR #49 (L_max sidecar layer) merged to main (f19cce5).
- `src/store/growth_dag.rs` (#50, stage 1): the base growth DAG on dated **pieces**: one per edge on
  anchor-seg stores, and one per `/arc_time_runs` date along an arc on arc-unit stores (cut at the vertex where the date
  changes). Rule: STHype `orient_growth_dag`, seeded from the annotated roots (each rootless part at its earliest
  piece), with the network-distance tie-break. `build(store, roots)`, `edge_dir`, `vertex_direction`.
- #52 direction layer: Layers > "Growth direction" (white chevrons; unoriented pieces in orange) and
  Colour > "growth direction" (colorcet CET-C2 by direction, colour wheel at the top right of the map). The DAG is built
  on demand from the user's own roots, else the store's `/root_nodes`, and cached in `App::growth_dag`, keyed by those
  roots.
- `examples/dag_agreement.rs` scores the DAG against `S_dag_<store>.csv`-shaped files and prints build time.
  `scripts/py_dag_reference.py` writes Python reference files (stage-1 rule only, and the full Python DAG; arc-unit
  stores folded back to arcs).

## 2. Findings that must not be re-litigated
- **The port is exact.** Against Python `build_growth_dag_from_activation` with the same rule only (tiebreak=distance,
  no flats/smoothing/bridging/root edges/hints): 99.97 % PNF2307A072_t37, 100 % STR2307A112_t25, 99.49 % of arcs on
  PNF2307A072_t37_arc2110.
- **Arc-unit stores need pieces, not whole arcs.** One direction per arc dated by its earliest point matched Python only
  92 %; pieces give 99.5 %.
- **Against the full Python DAG: 85.65 %** of 1.32 M edges (16 paper stores, 81–92 % per store). The gap is the
  stage 2 rules, not port errors.
- **No agreement target with the Python DAG** (Simon, 21 Dec): the Python rules are not optimal either. The reference
  becomes hand corrections (#51); rule variants are scored against those.
- **The distance-to-root tie-break must go** (Simon, 21 Dec): it flips direction mid-hypha where two roots' reach meets
  inside a same-date stretch, which is clearly visible on the direction colour map. Replace it with a branch hierarchy:
  #57. Porting Python's flat-runs rule only hides this, because it still ties back to distance.
- Build cost: 61 ms on PNF2307A080_t91 (190k edges, release): cheap enough to rebuild on every root change.

## 3. Paused work and how to resume
- Score again: `cargo run --release --example dag_agreement -- ~/"AMOLF-SHIMIZU Dropbox/DATA/SimonDataBank/paper_plates" ../AMF_Transport/scratch/tree_theory/dag_S [STORE ...]`
- Python references: `cd transport_paper && PYTHONPATH=. .venv/bin/python ../GrAMF/scripts/py_dag_reference.py OUT STORE ...`,
  then point dag_agreement at `OUT/stage1` or `OUT/full`.
- Look on screen: `./target/release/GrAMF <store>/stg_store.h5`; PNF2307A072_t37_arc2110 is a good arc-unit test store
  (35 roots).

## 4. Open decisions
- How #57's branch hierarchy is defined: STHype `temporal/hierarchy.py`, `/hyperedges`, or hand-annotated hyperedges.
- Whether stage 2's other Python rules (smoothed dates, bridged connectors, root edges oriented outward) are worth
  porting. Score each against #51 corrections before porting it.

## 5. Remaining steps
1. Merge the `feat/growth-dag` PR.
2. #51: hand-set orientations (annotation group keyed by edge_id plus s range for arc pieces) and added edges joining
   the DAG; refuse cycles; mark hand-set pieces on the #52 layer.
3. `dag_agreement` mode that scores rule variants against the corrections.
4. #57, then #53/#54 (native L_max/S on the DAG), #55 live recompute.

## 6. Verification status
- `cargo test --lib`: 68 passed (new: growth_dag ×3, direction-colour wrap, overlay `along`).
- Clippy: no warnings in the new code; the pre-existing ones are untouched. `cargo fmt` differs repo-wide, as on main.
- Seen on screen by Simon: chevrons and the CET-C2 direction map on PNF2307A072_t37_arc2110. Whole-plate speed with
  arrows on was not timed.
