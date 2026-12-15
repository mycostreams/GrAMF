//! Reading an OME-Zarr 0.5 image pyramid (axes t, y, x; uint8; 0 = no data), chunk by chunk
//! on a background thread.

use serde_json::Value;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use zarrs::array::{Array, CodecOptions, ArrayShardedExt, ArrayShardedReadableExt, ArrayShardedReadableExtCache};
use zarrs::filesystem::FilesystemStore;

/// One resolution of the pyramid, finest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub um_per_px: f64,
    /// Outer corner of pixel (0, 0) in volume µm, `[x, y]`.
    pub corner_um: [f64; 2],
    /// Image and chunk size in pixels, `[x, y]`.
    pub size: [u64; 2],
    pub chunk: [u64; 2],
}

impl Level {
    /// Chunk indices overlapping the volume-µm box, nearest to its centre first.
    pub fn chunks_in(&self, min: [f64; 2], max: [f64; 2]) -> Vec<[u64; 2]> {
        let range = |i: usize| {
            let chunk_um = self.chunk[i] as f64 * self.um_per_px;
            let n = self.size[i].div_ceil(self.chunk[i]) as f64;
            let lo = ((min[i] - self.corner_um[i]) / chunk_um).floor().clamp(0.0, n);
            let hi = ((max[i] - self.corner_um[i]) / chunk_um).ceil().clamp(0.0, n);
            lo as u64..hi as u64
        };
        let mut out: Vec<[u64; 2]> = range(1).flat_map(|y| range(0).map(move |x| [x, y])).collect();
        let centre = [0, 1].map(|i| ((min[i] + max[i]) / 2.0 - self.corner_um[i]) / self.um_per_px / self.chunk[i] as f64 - 0.5);
        out.sort_by(|a, b| {
            let d = |c: &[u64; 2]| (c[0] as f64 - centre[0]).hypot(c[1] as f64 - centre[1]);
            d(a).total_cmp(&d(b))
        });
        out
    }

    /// Volume-µm box of a chunk, `[x0, y0, x1, y1]`.
    pub fn chunk_um(&self, c: [u64; 2]) -> [f64; 4] {
        let at = |i: usize, n: u64| self.corner_um[i] + (n * self.chunk[i]) as f64 * self.um_per_px;
        [at(0, c[0]), at(1, c[1]), at(0, c[0] + 1), at(1, c[1] + 1)]
    }
}

/// The coarsest level whose pixel is at most `screen` µm, else the finest.
pub fn pick_level(levels: &[Level], screen: f64) -> usize {
    levels.iter().rposition(|l| l.um_per_px <= screen).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub level: usize,
    pub t: usize,
    /// `[x, y]`
    pub chunk: [u64; 2],
}

/// A decoded chunk and its grey-value histogram (bin 0 = no data).
pub struct Pixels {
    pub data: Vec<u8>,
    pub histogram: Box<[u32; 256]>,
}

pub struct Pyramid {
    pub levels: Vec<Level>,
    /// Frame id per t.
    pub frame_ids: Vec<String>,
    /// The registration run the volume was fused from.
    pub positions_sha256: String,
    pub gauge_group: Option<i64>,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    done: Receiver<(Key, Result<Pixels, String>)>,
}

#[derive(Default)]
struct Queue {
    wanted: VecDeque<Key>,
    busy: Option<Key>,
    closed: bool,
}

struct Source {
    array: Array<FilesystemStore>,
    shards: ArrayShardedReadableExtCache,
}

impl Source {
    fn read(&self, key: Key) -> Result<Pixels, String> {
        let [x, y] = key.chunk;
        let data: Vec<u8> = self
            .array
            .retrieve_subchunk_opt(&self.shards, &[key.t as u64, y, x], &CodecOptions::default())
            .map_err(|e| e.to_string())?;
        let mut histogram = Box::new([0; 256]);
        for &v in &data {
            histogram[v as usize] += 1;
        }
        Ok(Pixels { data, histogram })
    }
}

impl Pyramid {
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path.join("zarr.json"))
            .map_err(|e| format!("{} is not a readable OME-Zarr image: {e}", path.display()))?;
        let root: Value = serde_json::from_str(&text).map_err(|e| format!("{}/zarr.json: {e}", path.display()))?;
        let attrs = &root["attributes"];
        let image = &attrs["ome"]["multiscales"][0];
        let axes: Vec<&str> = image["axes"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
        if axes != ["t", "y", "x"] {
            return Err(format!("the image's axes are {axes:?}; GrAMF reads t, y, x"));
        }
        let store = Arc::new(FilesystemStore::new(path).map_err(|e| e.to_string())?);
        let mut levels = vec![];
        for d in image["datasets"].as_array().into_iter().flatten() {
            let name = d["path"].as_str().ok_or("a pyramid level has no path")?;
            let array = Array::open(store.clone(), &format!("/{name}")).map_err(|e| format!("level {name}: {e}"))?;
            levels.push(level(d, &array).map_err(|e| format!("level {name}: {e}")).map(|l| {
                let shards = ArrayShardedReadableExtCache::new(&array);
                (l, Source { array, shards })
            })?);
        }
        if levels.is_empty() {
            return Err("the image has no pyramid levels".into());
        }
        levels.sort_by(|a, b| a.0.um_per_px.total_cmp(&b.0.um_per_px));
        let (levels, sources): (Vec<Level>, Vec<Source>) = levels.into_iter().unzip();

        let meta = &attrs["amf_volume"];
        let frame_ids: Vec<String> =
            meta["frame_ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(Into::into)).collect();
        if sources.iter().any(|s| s.array.shape()[0] != frame_ids.len() as u64) {
            return Err(format!("the image names {} frame ids, which is not its length in t", frame_ids.len()));
        }
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, done) = channel();
        let shared = queue.clone();
        std::thread::spawn(move || load(&shared, &sources, &tx));
        Ok(Self {
            levels,
            frame_ids,
            positions_sha256: meta["positions_sha256"].as_str().unwrap_or("").into(),
            gauge_group: meta["gauge_group"].as_i64(),
            queue,
            done,
        })
    }

    /// Replaces what is waiting to load, most urgent first.
    pub fn request(&self, keys: Vec<Key>) {
        let (queue, wake) = &*self.queue;
        let mut q = queue.lock().unwrap();
        q.wanted = keys.into();
        if let Some(busy) = q.busy {
            q.wanted.retain(|k| *k != busy);
        }
        wake.notify_one();
    }

    /// Chunks read since the last call.
    pub fn loaded(&self) -> impl Iterator<Item = (Key, Result<Pixels, String>)> + '_ {
        self.done.try_iter()
    }
}

impl Drop for Pyramid {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap().closed = true;
        self.queue.1.notify_one();
    }
}

/// The loader thread: reads the most urgent wanted chunk until the pyramid is dropped.
fn load(shared: &(Mutex<Queue>, Condvar), sources: &[Source], tx: &Sender<(Key, Result<Pixels, String>)>) {
    let (queue, wake) = shared;
    loop {
        let mut q = queue.lock().unwrap();
        q.busy = None;
        let key = loop {
            if q.closed {
                return;
            }
            if let Some(key) = q.wanted.pop_front() {
                break key;
            }
            q = wake.wait(q).unwrap();
        };
        q.busy = Some(key);
        drop(q);
        if tx.send((key, sources[key.level].read(key))).is_err() {
            return;
        }
    }
}

/// Geometry of one level. OME-Zarr positions are pixel centres; GrAMF draws from the corner.
fn level(dataset: &Value, array: &Array<FilesystemStore>) -> Result<Level, String> {
    let (mut scale, mut centre) = (None, [0.0; 3]);
    for t in dataset["coordinateTransformations"].as_array().into_iter().flatten() {
        let values = |key: &str| serde_json::from_value::<[f64; 3]>(t[key].clone()).map_err(|e| format!("{key}: {e}"));
        match t["type"].as_str() {
            Some("scale") => scale = Some(values("scale")?),
            Some("translation") => centre = values("translation")?,
            _ => (),
        }
    }
    let [_, sy, sx] = scale.ok_or("no scale")?;
    if sx <= 0.0 || (sx - sy).abs() > 1e-9 * sx {
        return Err(format!("pixels are {sx} x {sy} µm; GrAMF needs square ones"));
    }
    let dtype = array.metadata().to_string();
    let dtype: Value = serde_json::from_str(&dtype).map_err(|e| e.to_string())?;
    if dtype["data_type"] != "uint8" {
        return Err(format!("data type {}; GrAMF reads uint8", dtype["data_type"]));
    }
    let shape = array.shape();
    let chunk = array.effective_subchunk_shape().ok_or("irregular chunks")?;
    let (&[_, h, w], [1, ch, cw]) = (shape, [chunk[0].get(), chunk[1].get(), chunk[2].get()]) else {
        return Err("chunks span more than one frame".into());
    };
    if ch > 4096 || cw > 4096 {
        return Err(format!("{cw} x {ch} px chunks are too large to draw"));
    }
    Ok(Level {
        um_per_px: sx,
        corner_um: [centre[2] - sx / 2.0, centre[1] - sx / 2.0],
        size: [w, h],
        chunk: [cw, ch],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels() -> Vec<Level> {
        [16.0, 32.0, 64.0, 128.0]
            .into_iter()
            .map(|um_per_px| Level {
                um_per_px,
                corner_um: [-842.0, -414.0],
                size: [(6565.0 * 16.0_f64 / um_per_px).ceil() as u64, (3239.0 * 16.0_f64 / um_per_px).ceil() as u64],
                chunk: [512, 512],
            })
            .collect()
    }

    #[test]
    fn level_is_the_coarsest_not_coarser_than_the_screen() {
        let l = levels();
        let pick = |um| pick_level(&l, um);
        assert_eq!([pick(0.5), pick(16.0), pick(31.9), pick(32.0), pick(100.0), pick(1e4)], [0, 0, 0, 1, 2, 3]);
    }

    #[test]
    fn chunks_cover_the_view_and_stay_inside_the_image() {
        let l = &levels()[0];
        assert_eq!(l.chunks_in([-1e6; 2], [1e6; 2]).len(), 13 * 7);
        assert!(l.chunks_in([-9e3, 0.0], [-1e3, 10.0]).is_empty(), "left of the image");
        // a 1 mm view inside chunk (2, 1)
        let [x0, y0, x1, y1] = l.chunk_um([2, 1]);
        assert_eq!(l.chunks_in([x0 + 10.0, y0 + 10.0], [x0 + 1010.0, y0 + 1010.0]), [[2, 1]]);
        // straddling a corner takes the four around it, and the boxes share edges
        assert_eq!(l.chunks_in([x1 - 1.0, y1 - 1.0], [x1 + 1.0, y1 + 1.0]).len(), 4);
        assert_eq!(l.chunk_um([3, 1])[0], x1);
    }

    /// Reads a tiny sharded zstd pyramid written by zarrs itself, through the loader thread.
    #[test]
    fn reads_a_sharded_chunk_in_the_background() {
        use zarrs::array::codec::{ZstdCodec, array_to_bytes::sharding::ShardingCodecBuilder};
        use zarrs::array::{ArrayBuilder, data_type};
        let dir = std::env::temp_dir().join(format!("gramf_pyramid_{}", std::process::id()));
        let store = Arc::new(FilesystemStore::new(&dir).unwrap());
        let mut sharding = ShardingCodecBuilder::new(vec![std::num::NonZeroU64::new(1).unwrap(), std::num::NonZeroU64::new(4).unwrap(), std::num::NonZeroU64::new(4).unwrap()], &data_type::uint8());
        sharding.bytes_to_bytes_codecs(vec![Arc::new(ZstdCodec::new(3, false))]);
        let array = ArrayBuilder::new(vec![2, 6, 10], vec![1, 8, 8], data_type::uint8(), 0u8)
            .array_to_bytes_codec(sharding.build_arc())
            .build(store, "/0")
            .unwrap();
        array.store_metadata().unwrap();
        // t = 1, shard x = 1: columns 8..16 (the image ends at 10), value = 10 * row + column
        let shard: Vec<u8> = (0..8).flat_map(|y| (8..16).map(move |x| if x < 10 && y < 6 { 10 * y + x } else { 0 })).collect();
        array.store_chunk(&[1, 0, 1], shard).unwrap();
        let root = serde_json::json!({"zarr_format": 3, "node_type": "group", "attributes": {
            "ome": {"version": "0.5", "multiscales": [{"axes": [{"name": "t"}, {"name": "y"}, {"name": "x"}], "datasets": [
                {"path": "0", "coordinateTransformations": [{"type": "scale", "scale": [1, 16, 16]},
                                                            {"type": "translation", "translation": [0, 108, 58]}]}]}]},
            "amf_volume": {"frame_ids": ["a", "b"], "positions_sha256": "3a", "gauge_group": 0}}});
        std::fs::write(dir.join("zarr.json"), root.to_string()).unwrap();

        let p = Pyramid::open(&dir).unwrap();
        assert_eq!(p.levels, [Level { um_per_px: 16.0, corner_um: [50.0, 100.0], size: [10, 6], chunk: [4, 4] }]);
        let key = Key { level: 0, t: 1, chunk: [2, 1] };
        p.request(vec![key]);
        let (got, pixels) = p.done.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        let pixels = pixels.unwrap();
        assert_eq!(got, key);
        assert_eq!(pixels.data, [48, 49, 0, 0, 58, 59, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(pixels.histogram[0], 12);
        // a shard that was never written is no data, not an error
        p.request(vec![Key { t: 0, ..key }]);
        let (_, empty) = p.done.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(empty.unwrap().histogram[0], 16);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
