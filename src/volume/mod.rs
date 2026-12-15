//! A registered 2D+t image volume shown behind the graph (DESIGN.md §11): the sidecar that
//! places a store in it, and its image pyramid.

mod pyramid;
mod sidecar;

pub use pyramid::{Key, Level, Pixels, Pyramid, pick_level};
pub use sidecar::{Entry, FILE_NAME, Sidecar};

use std::path::{Path, PathBuf};

/// A volume opened for one store.
pub struct ImageVolume {
    pub sidecar: PathBuf,
    /// Names of the sidecar's volumes, and which one this is.
    pub names: Vec<String>,
    pub index: usize,
    pub entry: Entry,
    pub pyramid: Pyramid,
    /// Per store timepoint, the volume's t index.
    frames: Vec<Option<usize>>,
    /// Why the placement should not be trusted: stale, or flagged by its own checks.
    pub warnings: Vec<String>,
}

impl ImageVolume {
    /// Opens volume `index` of the sidecar at `path` for a store.
    pub fn open(path: &Path, index: usize, fingerprint: &str, timepoints: &[i64]) -> Result<Self, String> {
        let sidecar = Sidecar::read(path)?;
        let entry = sidecar.volumes.get(index).ok_or("no such volume in the sidecar")?.clone();
        let pyramid = Pyramid::open(&path.parent().unwrap_or(Path::new("")).join(&entry.path))?;
        let frames = entry.frames(timepoints, &pyramid.frame_ids);
        let mut warnings = vec![];
        if sidecar.store.backbone_fingerprint != fingerprint {
            warnings.push("stale: the transform was made for another build of this store".into());
        }
        if entry.positions_sha256 != pyramid.positions_sha256 || pyramid.gauge_group != Some(entry.gauge_group) {
            warnings.push("stale: the volume comes from another registration run than the transform".into());
        }
        if !entry.ok {
            warnings.push(format!("flagged by its own checks: {}", entry.reasons.join("; ")));
        }
        Ok(Self {
            sidecar: path.to_path_buf(),
            names: sidecar.volumes.into_iter().map(|v| v.name).collect(),
            index,
            entry,
            pyramid,
            frames,
            warnings,
        })
    }

    /// The volume frame to draw at a store timepoint, and whether it really is that timepoint's:
    /// without one, the nearest timepoint that has a frame stands in (drawn greyed out).
    pub fn frame(&self, timepoint: usize) -> Option<(usize, bool)> {
        nearest_frame(&self.frames, timepoint)
    }

    /// Frames of the timepoints around `timepoint`, and then of all of them.
    pub fn neighbours(&self, timepoint: usize) -> impl Iterator<Item = usize> + '_ {
        [timepoint + 1, timepoint.wrapping_sub(1)].into_iter().filter_map(|i| *self.frames.get(i)?)
    }

    pub fn all_frames(&self) -> impl Iterator<Item = usize> + '_ {
        self.frames.iter().flatten().copied()
    }
}

fn nearest_frame(frames: &[Option<usize>], timepoint: usize) -> Option<(usize, bool)> {
    let i = (0..frames.len()).filter(|&i| frames[i].is_some()).min_by_key(|i| i.abs_diff(timepoint))?;
    Some((frames[i]?, i == timepoint))
}

#[cfg(test)]
mod tests {
    use super::nearest_frame;

    #[test]
    fn a_timepoint_without_a_frame_borrows_the_nearest_and_says_so() {
        let frames = [Some(4), None, None, None, Some(9)];
        assert_eq!(nearest_frame(&frames, 0), Some((4, true)));
        assert_eq!(nearest_frame(&frames, 1), Some((4, false)));
        assert_eq!(nearest_frame(&frames, 3), Some((9, false)));
        assert_eq!(nearest_frame(&[None, None], 0), None);
    }
}
