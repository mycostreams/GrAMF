//! Controls for the registered image under the graph, and how it was registered.

use super::*;
use crate::volume::ImageVolume;

pub(super) const NO_IMAGE: &str = "no image at this time";

/// The current timepoint has no frame in the volume.
pub(super) fn missing(image: &ImageLayer, timeline: Option<&Timeline>) -> bool {
    match (image.volume(), timeline) {
        (Some(v), Some(t)) => !v.frame(t.index).is_some_and(|(_, exact)| exact),
        _ => false,
    }
}

pub(super) fn section(
    ui: &mut egui::Ui,
    style: &mut ImageStyle,
    image: &ImageLayer,
    timeline: Option<&Timeline>,
    actions: &mut UiActions,
) {
    let Some(volume) = image.volume() else {
        ui.label(egui::RichText::new("no image volume (File > Open image volume…)").weak());
        return;
    };
    ui.horizontal(|ui| {
        ui.checkbox(&mut style.on, "Image").on_hover_text("show or hide the registered image (I)");
        if volume.names.len() > 1 {
            egui::ComboBox::from_id_salt("volume").selected_text(&volume.entry.name).show_ui(ui, |ui| {
                for (i, name) in volume.names.iter().enumerate() {
                    if ui.selectable_label(i == volume.index, name).clicked() {
                        actions.volume_index = Some(i);
                    }
                }
            });
        }
        if style.on && image.loading > 0 {
            ui.label(egui::RichText::new("loading…").weak());
        }
    });
    for w in &volume.warnings {
        ui.colored_label(egui::Color32::YELLOW, w);
    }
    if !style.on {
        return;
    }
    if missing(image, timeline) {
        ui.colored_label(egui::Color32::YELLOW, NO_IMAGE).on_hover_text("the nearest frame is shown greyed out");
    }
    if let Some(e) = &image.error {
        ui.colored_label(egui::Color32::LIGHT_RED, "parts of the image could not be read")
            .on_hover_text(format!("{e}\n\nFiles that are online-only in Dropbox must be made available offline."));
    }
    ui.add(egui::Slider::new(&mut style.opacity, 0.0..=1.0).text("opacity"));
    ui.checkbox(&mut style.auto, "auto contrast").on_hover_text("1st to 99th percentile of the image in view");
    let [lo, hi] = &mut style.range;
    let black = ui.add(egui::Slider::new(lo, 0.0..=254.0).integer().text("black"));
    let white = ui.add(egui::Slider::new(hi, 1.0..=255.0).integer().text("white"));
    if black.changed() || white.changed() {
        style.auto = false;
        if black.changed() {
            *hi = hi.max(*lo + 1.0);
        } else {
            *lo = lo.min(*hi - 1.0);
        }
    }
}

pub(super) fn inspector(ui: &mut egui::Ui, volume: &ImageVolume) {
    egui::CollapsingHeader::new("Image volume").id_salt("image_volume").show(ui, |ui| {
        let (e, t) = (&volume.entry, &volume.entry.store_to_volume);
        egui::Grid::new("image_volume").num_columns(2).show(ui, |ui| {
            let mut row = |key: &str, value: String| {
                ui.label(egui::RichText::new(key).weak());
                ui.label(value);
                ui.end_row();
            };
            row("volume", e.name.clone());
            row("rotation", format!("{:.3}°", t.theta_deg));
            row("shift", format!("{:.1}, {:.1} µm", t.tx_um, t.ty_um));
            row("method", e.method.clone());
            if let Some(r) = &e.residuals {
                let um = |v: Option<f64>| v.map_or("—".into(), |v| format!("{v:.0} µm"));
                row("residual", format!("{} median, {} max", um(r.median_um), um(r.max_um)));
                row("", format!("in {} windows of {:.0} mm", r.n_windows, r.window_um / 1000.0));
            }
            row("checks", if e.ok { "passed".into() } else { e.reasons.join("; ") });
            let um: Vec<String> = volume.pyramid.levels.iter().map(|l| format!("{}", l.um_per_px)).collect();
            row("levels", format!("{} µm/px", um.join(", ")));
            row("run", e.positions_sha256.chars().take(12).collect());
        });
        ui.label(egui::RichText::new(volume.sidecar.display().to_string()).weak().small());
    });
}
