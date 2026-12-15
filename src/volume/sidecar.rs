//! `volume_registration.json` (schema 1): where a store lies in a registered volume. Written by
//! STHype's `register_store_to_volume`; GrAMF only reads it.

use serde::Deserialize;
use std::path::Path;

pub const FILE_NAME: &str = "volume_registration.json";
const CONVENTION: &str = "P' = R(theta) P + t, x right, y down";

#[derive(Deserialize, Clone, Debug)]
pub struct Sidecar {
    schema_version: u32,
    pub store: StoreRef,
    pub volumes: Vec<Entry>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct StoreRef {
    pub backbone_fingerprint: String,
}

/// One volume the store is registered to.
#[derive(Deserialize, Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// Relative to the sidecar's folder, unless absolute.
    pub path: String,
    pub positions_sha256: String,
    pub gauge_group: i64,
    pub store_to_volume: Rigid,
    pub method: String,
    pub residuals: Option<Residuals>,
    pub ok: bool,
    #[serde(default)]
    pub reasons: Vec<String>,
    pub time_map: Vec<TimeEntry>,
}

/// Store µm to volume µm: `P' = R(theta) P + t`, x right, y down.
#[derive(Deserialize, Clone, Debug)]
pub struct Rigid {
    pub theta_deg: f64,
    pub tx_um: f64,
    pub ty_um: f64,
    convention: String,
}

impl Rigid {
    pub fn store_to_volume(&self, p: [f64; 2]) -> [f64; 2] {
        let (s, c) = self.theta_deg.to_radians().sin_cos();
        [c * p[0] - s * p[1] + self.tx_um, s * p[0] + c * p[1] + self.ty_um]
    }

    pub fn volume_to_store(&self, p: [f64; 2]) -> [f64; 2] {
        let (s, c) = self.theta_deg.to_radians().sin_cos();
        let (x, y) = (p[0] - self.tx_um, p[1] - self.ty_um);
        [c * x + s * y, -s * x + c * y]
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct Residuals {
    pub window_um: f64,
    pub n_windows: usize,
    pub median_um: Option<f64>,
    pub max_um: Option<f64>,
}

/// The volume frame of one store timepoint; no `frame_id` when the volume has none near it.
#[derive(Deserialize, Clone, Debug)]
pub struct TimeEntry {
    pub utc: i64,
    pub frame_id: Option<String>,
}

impl Sidecar {
    pub fn read(path: &Path) -> Result<Self, String> {
        Self::parse(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
    }

    fn parse(text: &str) -> Result<Self, String> {
        let s: Self = serde_json::from_str(text).map_err(|e| format!("not a volume registration: {e}"))?;
        if s.schema_version != 1 {
            return Err(format!("schema version {} is newer than this GrAMF reads (1)", s.schema_version));
        }
        if s.volumes.is_empty() {
            return Err("it lists no volumes".into());
        }
        if let Some(v) = s.volumes.iter().find(|v| v.store_to_volume.convention != CONVENTION) {
            return Err(format!("unknown transform convention \"{}\"", v.store_to_volume.convention));
        }
        Ok(s)
    }
}

impl Entry {
    /// Per store timepoint, the volume's t index. Matched by UTC and frame id rather than by
    /// position, so a store or volume with other frames than the sidecar's shows no image
    /// instead of a wrong one.
    pub fn frames(&self, timepoints: &[i64], frame_ids: &[String]) -> Vec<Option<usize>> {
        timepoints
            .iter()
            .map(|t| {
                let id = self.time_map.iter().find(|e| e.utc == *t)?.frame_id.as_ref()?;
                frame_ids.iter().position(|f| f == id)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"{"schema_version": 1,
        "store": {"backbone_fingerprint": "1ac5", "anchor": "a.geojson"},
        "volumes": [{"name": "raw", "path": "../raw.ome.zarr", "positions_sha256": "3a91", "gauge_group": 0,
            "store_to_volume": {"theta_deg": 1.0587, "tx_um": 1543.42, "ty_um": -2744.28,
                                "convention": "P' = R(theta) P + t, x right, y down"},
            "method": "pose_chain+image_fit",
            "residuals": {"window_um": 4000.0, "n_windows": 0, "median_um": null, "max_um": null, "windows": []},
            "ok": false, "reasons": ["only 0 windows"],
            "time_map": [{"timepoint": 0, "utc": 100, "frame_id": "a", "page": 0, "dt_s": 0.0},
                         {"timepoint": 1, "utc": 200, "frame_id": null, "page": null, "dt_s": null},
                         {"timepoint": 2, "utc": 300, "frame_id": "c", "page": 2, "dt_s": 5.0}]}]}"#;

    #[test]
    fn parses_schema_1_and_refuses_the_rest() {
        let s = Sidecar::parse(TEXT).unwrap();
        assert_eq!(s.store.backbone_fingerprint, "1ac5");
        let v = &s.volumes[0];
        assert!(!v.ok && v.reasons.len() == 1 && v.residuals.as_ref().unwrap().median_um.is_none());
        assert!(Sidecar::parse(&TEXT.replace("\"schema_version\": 1", "\"schema_version\": 2")).is_err());
        assert!(Sidecar::parse(&TEXT.replace("y down", "y up")).is_err());
        assert!(Sidecar::parse("{}").is_err());
    }

    #[test]
    fn transform_round_trips_and_turns_x_towards_y() {
        let mut r = Sidecar::parse(TEXT).unwrap().volumes[0].store_to_volume.clone();
        let p = [81_157.7, 33_585.5];
        let q = r.volume_to_store(r.store_to_volume(p));
        assert!((p[0] - q[0]).abs() < 1e-6 && (p[1] - q[1]).abs() < 1e-6);
        (r.theta_deg, r.tx_um, r.ty_um) = (90.0, 10.0, 0.0);
        let q = r.store_to_volume([1.0, 0.0]);
        assert!((q[0] - 10.0).abs() < 1e-9 && (q[1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn timepoints_map_by_utc_and_frame_id() {
        let v = &Sidecar::parse(TEXT).unwrap().volumes[0];
        let ids = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(v.frames(&[100, 200, 300], &ids(&["a", "b", "c"])), [Some(0), None, Some(2)]);
        // an extra volume frame shifts the index; a missing one, or an unknown timepoint, has no image
        assert_eq!(v.frames(&[100, 300, 400], &ids(&["z", "a"])), [Some(1), None, None]);
    }
}
