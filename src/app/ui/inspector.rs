//! The Inspector panel: the selected edge, node or hyperedge, its annotations and raw rows.

use super::*;

/// Property rows for the selection, then the annotation fields. Returns a new selection if
/// the user asked for one, and any annotation edits.
#[allow(clippy::too_many_arguments)]
pub(super) fn inspector(
    ui: &mut egui::Ui,
    store: &Store,
    sel: Selection,
    timeline: Option<&Timeline>,
    annot: Option<&mut AnnotationState>,
    raw: Option<&(usize, Vec<crate::devtools::RawTable>)>,
    raw_wanted: &mut bool,
    boxed: &[usize],
) -> (Option<Selection>, Vec<Op>) {
    let mut select = None;
    let mut ops = vec![];
    let row = |ui: &mut egui::Ui, key: &str, value: String| {
        ui.label(egui::RichText::new(key).weak());
        ui.label(value);
        ui.end_row();
    };
    // Two rows: the frame index, and the time in the slider's current unit.
    let appears = |ui: &mut egui::Ui, t: f32| {
        if !t.is_finite() {
            return row(ui, "appears", "—".into());
        }
        row(ui, "appears", format!("frame {}", t as usize));
        if let Some(tl) = timeline.filter(|tl| (t as usize) < tl.axis.len())
            && tl.unit != TimeUnit::Frame
        {
            row(ui, "", tl.axis.label(t as usize, tl.unit));
        }
    };
    match sel {
        Selection::Edge(e) => {
            ui.strong(format!("Edge {e}"));
            egui::Grid::new("edge").num_columns(2).show(ui, |ui| {
                if let Some([u, v]) = store.edge_nodes.get(e) {
                    row(ui, "nodes", format!("{u} – {v}"));
                }
                row(ui, "length", format!("{:.1} µm", store.edge_length_um[e]));
                appears(ui, store.edge_t[e]);
                if let (false, Some(tl)) = (store.width_t.is_empty(), timeline) {
                    row(
                        ui,
                        "width now",
                        match store.width_at(e, Some(tl.index)) {
                            Some(w) => format!("{w:.2} µm (frame {})", tl.index),
                            None => "not measured yet".into(),
                        },
                    );
                }
                row(
                    ui,
                    "width (pooled)",
                    match store.width[e] {
                        Some((w, se)) => format!("{w:.2} ± {se:.2} µm"),
                        None => "not measured".into(),
                    },
                );
                let h = store.hyperedge[e];
                row(ui, "hyperedge", if h >= 0 { h.to_string() } else { "none".into() });
            });
            let h = store.hyperedge[e];
            if h >= 0 && ui.button(format!("Select hyperedge {h}")).clicked() {
                select = Some(Selection::Hyperedge(h));
            }
            if let Some(st) = annot {
                if let Some(&m) = st.own.hyperedge_owner().get(&(e as i64))
                    && ui.button(format!("Select your hyperedge M{m}")).clicked()
                {
                    select = Some(Selection::Manual(m));
                }
                ops = annotate::inspector_section(ui, st, Target::Edge(e));
            }
            ui.separator();
            let section = egui::CollapsingHeader::new("Raw rows").id_salt("raw_rows").show(ui, |ui| match raw {
                Some((re, tables)) if *re == e => raw_tables(ui, tables),
                _ => {
                    ui.label(egui::RichText::new("loading…").weak());
                }
            });
            *raw_wanted = section.body_returned.is_some();
        }
        Selection::Node(n) => {
            let edges = store.incident_edges(n);
            ui.strong(format!("Node {}", store.node_ids[n]));
            egui::Grid::new("node").num_columns(2).show(ui, |ui| {
                let [x, y] = store.node_pos[n];
                row(ui, "position", format!("{x:.1}, {y:.1} µm"));
                row(ui, "degree", edges.len().to_string());
                appears(ui, store.node_t[n]);
            });
            ui.label(egui::RichText::new("edges").weak());
            ui.horizontal_wrapped(|ui| {
                for e in edges {
                    if ui.link(e.to_string()).clicked() {
                        select = Some(Selection::Edge(e));
                    }
                }
            });
            if let Some(st) = annot {
                let id = store.node_ids[n];
                let through: Vec<i64> = st.own.hyperedges.iter().filter(|(_, h)| h.interior().contains(&id)).map(|(&h, _)| h).collect();
                for h in through {
                    if ui.button(format!("Split your hyperedge M{h} here")).clicked() {
                        let new_id = st.own.next_hyperedge_id();
                        if let Some(changes) = crate::annotations::split_changes(&st.own.hyperedges, h, id, new_id) {
                            ops.push(Op::SetManualHyperedges(changes));
                            select = Some(Selection::Manual(new_id));
                        }
                    }
                }
                ops.extend(annotate::inspector_section(ui, st, Target::Node(id)));
            }
        }
        Selection::Box => {
            let length: f32 = boxed.iter().map(|&e| store.edge_length_um[e]).sum();
            ui.strong("Box selection");
            egui::Grid::new("box").num_columns(2).show(ui, |ui| {
                row(ui, "edges", boxed.len().to_string());
                row(ui, "length", format!("{length:.1} µm"));
            });
            ui.label(egui::RichText::new("File > Export tables… can export just these edges").weak().small());
        }
        Selection::Added(id) => {
            ui.strong(format!("Added edge {id}"));
            let Some(st) = annot else {
                return (select, ops);
            };
            let mine = st.own.added.iter().find(|a| a.id == id).copied();
            let found = mine
                .map(|a| (st.author.clone(), a))
                .or_else(|| st.others.iter().find_map(|(o, _)| o.added.iter().find(|a| a.id == id).map(|a| (o.author.clone(), *a))));
            let layer = |author: &str| {
                if author == st.author { Some(&st.own) } else { st.others.iter().map(|(o, _)| o).find(|o| o.author == author) }
            };
            if let Some((author, a)) = found {
                let junction = layer(&author).and_then(|l| l.t_junction_of(&a));
                egui::Grid::new("added").num_columns(2).show(ui, |ui| {
                    row(ui, "nodes", format!("{} – {}", a.u, a.v));
                    if let Some(n) = junction {
                        row(ui, "T-junction", format!("edge {} at {:.1} µm along its arc", n.edge_id, n.s_um));
                    }
                    row(ui, "author", author);
                });
            }
            if let Some(a) = mine {
                let split = st.own.t_junction_of(&a);
                let changes = st.own.unbridge_changes(a.id, split.map(|n| n.id));
                let mut button = ui.add_enabled(changes.is_ok(), egui::Button::new("Remove"));
                if let Err(h) = changes {
                    button = button.on_disabled_hover_text(format!("your hyperedge M{h} uses it: shorten or delete that first"));
                }
                if button.clicked() {
                    // hyperedges running past the split node lose it first
                    ops.extend(changes.ok().filter(|c| !c.is_empty()).map(Op::SetManualHyperedges));
                    // a bridge goes together with its split node
                    ops.push(match split {
                        Some(n) => Op::RemoveTJunction(n, a),
                        None => Op::RemoveAddedEdge(a),
                    });
                }
            }
        }
        Selection::Hyperedge(h) => {
            let edges = store.hyperedge_edges(h);
            let length: f32 = edges.iter().map(|&e| store.edge_length_um[e]).sum();
            let first = edges.iter().map(|&e| store.edge_t[e]).fold(f32::INFINITY, f32::min);
            ui.strong(format!("Hyperedge {h}"));
            egui::Grid::new("hyperedge").num_columns(2).show(ui, |ui| {
                row(ui, "edges", edges.len().to_string());
                row(ui, "length", format!("{length:.1} µm"));
                appears(ui, first);
            });
            if let Some(st) = annot {
                let copy = ui.button("Copy to your hyperedges").on_hover_text("start from the pipeline's grouping and fix it by hand");
                if copy.clicked() {
                    match super::super::hyperedge_tool::copy_pipeline(store, &st.own, h) {
                        Ok(op) => {
                            let id = st.own.next_hyperedge_id();
                            ops.push(op);
                            select = Some(Selection::Manual(id));
                        }
                        Err(msg) => st.hyperedge_msg = Some(msg),
                    }
                }
                if let Some(msg) = &st.hyperedge_msg {
                    ui.label(egui::RichText::new(msg).weak().small());
                }
            }
        }
        Selection::Manual(id) => {
            let Some(st) = annot else {
                return (select, ops);
            };
            manual_hyperedge(ui, store, st, id, timeline, &mut select, &mut ops);
        }
    }
    (select, ops)
}

/// One of the user's hand-annotated hyperedges: its numbers, name and parent, and the edits
/// that reshape it.
fn manual_hyperedge(
    ui: &mut egui::Ui,
    store: &Store,
    st: &mut AnnotationState,
    id: i64,
    timeline: Option<&Timeline>,
    select: &mut Option<Selection>,
    ops: &mut Vec<Op>,
) {
    use crate::annotations::{ManualHyperedge, delete_changes, join_changes};
    ui.strong(format!("Your hyperedge M{id}"));
    let Some(h) = st.own.hyperedges.get(&id).cloned() else {
        ui.label(egui::RichText::new("deleted").weak());
        return;
    };
    let set = |changes: Vec<(i64, Option<ManualHyperedge>)>| Op::SetManualHyperedges(changes);
    let length = super::super::hyperedge_tool::length(store, &st.own, &h);
    let first =
        h.edges.iter().filter(|&&e| (e as usize) < store.edge_t.len()).map(|&e| store.edge_t[e as usize]).fold(f32::INFINITY, f32::min);
    egui::Grid::new("manual_hyperedge").num_columns(2).show(ui, |ui| {
        let row = |ui: &mut egui::Ui, key: &str, value: String| {
            ui.label(egui::RichText::new(key).weak());
            ui.label(value);
            ui.end_row();
        };
        row(ui, "edges", h.edges.len().to_string());
        row(ui, "length", format!("{length:.1} µm"));
        row(ui, "base → tip", format!("node {} → node {}", h.base().unwrap_or(-1), h.tip().unwrap_or(-1)));
        if first.is_finite() {
            let label = timeline
                .filter(|tl| (first as usize) < tl.axis.len() && tl.unit != TimeUnit::Frame)
                .map_or(String::new(), |tl| format!(" ({})", tl.axis.label(first as usize, tl.unit)));
            row(ui, "appears", format!("frame {}{label}", first as usize));
        }
    });

    // name
    if st.hyperedge_name.as_ref().map(|n| n.0) != Some(id) {
        st.hyperedge_name = Some((id, h.name.clone()));
    }
    if let Some((_, name)) = st.hyperedge_name.as_mut() {
        let field = ui.add(egui::TextEdit::singleline(name).hint_text("name").desired_width(160.0));
        if field.lost_focus() && name.trim() != h.name {
            ops.push(set(vec![(id, Some(ManualHyperedge { name: name.trim().to_string(), ..h.clone() }))]));
        }
    }

    // parent
    ui.horizontal(|ui| match (h.parent, h.branch_node) {
        (Some(p), b) => {
            if ui.link(format!("branch of M{p}")).clicked() {
                *select = Some(Selection::Manual(p));
            }
            if let Some(b) = b {
                ui.label(egui::RichText::new(format!("at node {b}")).weak());
            }
            if ui.small_button("clear").clicked() {
                ops.push(set(vec![(id, Some(ManualHyperedge { parent: None, branch_node: None, ..h.clone() }))]));
            }
        }
        (None, _) => {
            ui.label(egui::RichText::new("no parent").weak());
            // a hyperedge passing through its base can be named as the parent
            if let Some(p) = h.base().and_then(|b| st.own.hyperedge_through(b)).filter(|&p| p != id)
                && ui.small_button(format!("branch of M{p}")).clicked()
            {
                ops.push(set(vec![(id, Some(ManualHyperedge { parent: Some(p), branch_node: h.base(), ..h.clone() }))]));
            }
        }
    });
    let children: Vec<i64> = st.own.hyperedges.iter().filter(|(_, c)| c.parent == Some(id)).map(|(&c, _)| c).collect();
    if !children.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("branches").weak());
            for c in children {
                if ui.link(format!("M{c}")).clicked() {
                    *select = Some(Selection::Manual(c));
                }
            }
        });
    }

    ui.separator();
    let extending = st.active_hyperedge == Some(id);
    ui.horizontal_wrapped(|ui| {
        if extending {
            if ui.button("Done").on_hover_text("stop extending (Enter)").clicked() {
                st.finish_hyperedge();
            }
        } else if ui.button("Extend").on_hover_text("Hyperedge tool: click nodes beyond its tip").clicked() {
            st.activate_hyperedge(id);
            st.tool = super::super::annotate::Tool::Hyperedge;
        }
        if ui.add_enabled(!h.edges.is_empty(), egui::Button::new("Remove last edge")).clicked() {
            ops.push(set(vec![(id, Some(h.without_last_step()))]));
        }
        if ui.button("Reverse").on_hover_text("swap base and tip, e.g. to extend the base").clicked() {
            ops.push(set(vec![(id, Some(h.reversed()))]));
        }
    });
    // join another hyperedge that meets the tip (split: select an interior node)
    ui.horizontal_wrapped(|ui| {
        let tip = h.tip();
        for (&other, _) in st.own.hyperedges.iter().filter(|(o, x)| **o != id && (x.base() == tip || x.tip() == tip)) {
            if let Some(changes) = join_changes(&st.own.hyperedges, id, other)
                && ui.button(format!("Join M{other}")).on_hover_text("append it at this tip").clicked()
            {
                ops.push(set(changes));
            }
        }
    });
    ui.label(egui::RichText::new("To split it, select one of its nodes.").weak().small());
    if ui.button("Delete").clicked() {
        if st.active_hyperedge == Some(id) {
            st.active_hyperedge = None;
        }
        ops.push(set(delete_changes(&st.own.hyperedges, id)));
        *select = None;
    }
}

/// One small table per dataset: column names, then the rows about the selected edge.
fn raw_tables(ui: &mut egui::Ui, tables: &[crate::devtools::RawTable]) {
    for t in tables.iter().filter(|t| !t.rows.is_empty()) {
        ui.label(egui::RichText::new(format!("{}  ({} rows)", t.dataset, t.rows.len())).strong().small());
        egui::Grid::new(&t.dataset).striped(true).show(ui, |ui| {
            for c in &t.columns {
                ui.label(egui::RichText::new(c).weak().small());
            }
            ui.end_row();
            for row in &t.rows {
                for v in row {
                    ui.monospace(v);
                }
                ui.end_row();
            }
        });
        ui.add_space(4.0);
    }
}
