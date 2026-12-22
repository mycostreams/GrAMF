//! The map legend and colour bar.

use super::*;

/// Colour scale with its end values, for the continuous colour-by modes. Clicking the bar
/// opens a menu of colormaps.
pub(super) fn legend(ui: &mut egui::Ui, store: &Store, layers: &mut Layers, timeline: Option<&Timeline>, own: Option<&Annotations>) {
    let (lo, hi) = match layers.colour_by {
        ColourBy::TFirst => {
            let last = timeline.map_or(0, |t| t.axis.len().saturating_sub(1));
            ("frame 0".to_string(), format!("frame {last}"))
        }
        ColourBy::Width => match crate::colour::width_range(store) {
            Some((lo, hi)) => (format!("≤ {lo:.1} µm"), format!("≥ {hi:.1} µm")),
            None => {
                ui.label(egui::RichText::new("no widths in this store").weak());
                return;
            }
        },
        ColourBy::LnS | ColourBy::LnSe => {
            let col = layers.colour_by.s_column().unwrap_or(0);
            match &store.s_dag {
                None => {
                    ui.label(egui::RichText::new("no S_dag.csv next to this store").weak());
                    return;
                }
                Some(s) if !s.iter().any(|r| r[col] > 0.0) => {
                    ui.label(egui::RichText::new("no S_e in this store's S_dag.csv").weak());
                    return;
                }
                Some(_) => ("≤ 10³ µm²".to_string(), "≥ 10⁷ µm²".to_string()),
            }
        }
        ColourBy::LMax | ColourBy::LMaxApical => {
            let col = layers.colour_by.lmax_column().unwrap_or(0);
            match &store.l_max {
                None => {
                    ui.label(egui::RichText::new("no Lmax.csv next to this store").weak());
                    return;
                }
                Some(l) if !l.iter().any(|r| r[col] > 0.0) => {
                    ui.label(egui::RichText::new("no L_max_apical in this store's Lmax.csv").weak());
                    return;
                }
                Some(_) if layers.scale.linear => {
                    let top = crate::colour::lmax_linear_max(store, col).unwrap_or(0.0) / 1000.0;
                    ("0 mm".to_string(), format!("≥ {top:.1} mm"))
                }
                Some(_) => ("≤ 0.1 mm".to_string(), "≥ 30 mm".to_string()),
            }
        }
        ColourBy::GrowthDir => {
            ui.label(egui::RichText::new("direction of growth: wheel at the top right of the map; grey: none").weak());
            return;
        }
        _ => return,
    };
    let bar = ui
        .horizontal(|ui| {
            let size = egui::vec2((ui.available_width() - 28.0).clamp(60.0, 160.0), 10.0);
            let bar = colour_bar(ui, layers.scale, size, egui::Sense::click())
                .on_hover_text(if layers.colour_by.s_column().is_some() {
                    format!(
                        "{}, ln S; dashed: v_b knee S0 = 1.4×10⁵ µm²; grey: no S — click to change the colormap",
                        layers.scale.cmap.name()
                    )
                } else if layers.colour_by.lmax_column().is_some() {
                    let mapping = if layers.scale.linear { "linear (0 to the 95th percentile)" } else { "log" };
                    format!("{}, L_max {mapping}; grey: no L_max — click to change the colormap", layers.scale.cmap.name())
                } else {
                    format!("{} — click to change the colormap", layers.scale.cmap.name())
                })
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            // ⇄ is only in the bundled monospace font (Hack), so ask for monospace explicitly
            let icon = egui::RichText::new("⇄").monospace();
            if ui.selectable_label(layers.scale.reversed, icon).on_hover_text("reverse the colormap").clicked() {
                layers.scale.reversed = !layers.scale.reversed;
            }
            if layers.colour_by.lmax_column().is_some() {
                let text = if layers.scale.linear { "lin" } else { "log" };
                if ui.selectable_label(false, text).on_hover_text("switch between a log and a linear L_max scale").clicked() {
                    layers.scale.linear = !layers.scale.linear;
                }
            }
            if layers.colour_by.s_column().is_some() {
                // v_b knee, dashed white on a dark outline as in S_maps_filmed.py
                let x = bar.rect.left() + bar.rect.width() * crate::colour::s_unit(crate::colour::S_KNEE_UM2);
                let line = [egui::pos2(x, bar.rect.top()), egui::pos2(x, bar.rect.bottom())];
                ui.painter().line_segment(line, egui::Stroke::new(2.5, egui::Color32::BLACK));
                ui.painter().extend(egui::Shape::dashed_line(&line, egui::Stroke::new(1.2, egui::Color32::WHITE), 2.0, 1.5));
            }
            bar
        })
        .inner;
    egui::Popup::menu(&bar).show(|ui| {
        for cmap in Cmap::ALL {
            let row = ui.horizontal(|ui| {
                let preview = Scale { cmap, ..layers.scale };
                colour_bar(ui, preview, egui::vec2(90.0, 10.0), egui::Sense::hover());
                ui.selectable_label(layers.scale.cmap == cmap, cmap.name())
            });
            if row.inner.clicked() || row.response.interact(egui::Sense::click()).clicked() {
                layers.scale.cmap = cmap;
                ui.close();
            }
        }
    });
    ui.horizontal(|ui| {
        ui.small(lo);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.small(hi));
    });
    if layers.colour_by.s_column().is_some() {
        let added = own.into_iter().flat_map(|a| &a.added).map(|e| (e.u, e.v));
        let n = crate::store::s_dag::added_without_s(&store.s_added, added);
        if n > 0 {
            ui.label(egui::RichText::new(format!("S is out of date: {n} of your added edges not in it")).small().color(ui.visuals().warn_fg_color))
                .on_hover_text("S is read from the S_dag CSV next to the store and does not change as you draw. Publish to store, rerun dag_S.py and reopen the store. Edges that appear after the flow session are never in S.");
        }
    }
}

/// Paints the scale left to right into a new `size` rect.
fn colour_bar(ui: &mut egui::Ui, cmap: Scale, size: egui::Vec2, sense: egui::Sense) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, sense);
    const STEPS: usize = 32;
    for i in 0..STEPS {
        let [r, g, b, _] = cmap.sample(i as f32 / (STEPS - 1) as f32);
        let x0 = rect.left() + rect.width() * i as f32 / STEPS as f32;
        let x1 = rect.left() + rect.width() * (i + 1) as f32 / STEPS as f32;
        ui.painter().rect_filled(
            egui::Rect::from_x_y_ranges(x0..=x1, rect.y_range()),
            0.0,
            egui::Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8),
        );
    }
    response
}

/// The growth-direction colour wheel (colorcet CET-C2), centred at `centre` in points: a ring
/// whose colour at each screen direction is the colour of growth that way.
pub(super) fn direction_wheel(painter: &egui::Painter, centre: egui::Pos2) {
    const N: usize = 64;
    let (r_in, r_out) = (14.0, 30.0);
    painter.circle_filled(centre, r_out + 3.0, egui::Color32::from_black_alpha(160));
    for k in 0..N {
        let a = |k: f32| std::f32::consts::TAU * k / N as f32;
        let (a0, a1) = (a(k as f32), a(k as f32 + 1.02)); // a hair of overlap: no seams
        let at = |a: f32, r: f32| centre + egui::vec2(a.cos(), a.sin()) * r;
        let [r, g, b, _] = crate::colour::direction_colour(a(k as f32 + 0.5));
        let colour = egui::Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
        painter.add(egui::Shape::convex_polygon(
            vec![at(a0, r_in), at(a0, r_out), at(a1, r_out), at(a1, r_in)],
            colour,
            egui::Stroke::NONE,
        ));
    }
    painter.text(
        centre + egui::vec2(0.0, r_out + 6.0),
        egui::Align2::CENTER_TOP,
        "growth direction",
        egui::FontId::proportional(11.0),
        egui::Color32::WHITE,
    );
}
