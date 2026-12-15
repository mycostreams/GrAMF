//! The registered image under the graph: an LRU cache of chunk textures, filled by the
//! volume's loader thread, and one textured quad per visible chunk.

use crate::volume::{ImageVolume, Key, pick_level};
use std::collections::{HashMap, HashSet};
use web_time::Instant;
use wgpu::util::DeviceExt;

/// Chunk textures kept, besides the coarsest level, which is kept for every frame so that
/// scrubbing always has something to show. 256 chunks of 512² are 64 MB.
const CACHE: usize = 256;
/// Opacity of a stand-in frame at a timepoint without an image, relative to the normal one.
const STAND_IN: f32 = 0.3;

/// How the image is drawn; set from the Layers panel.
#[derive(Clone, Copy, PartialEq)]
pub struct ImageStyle {
    pub on: bool,
    pub opacity: f32,
    /// Contrast follows the 1st-99th percentile of the visible chunks.
    pub auto: bool,
    /// Grey values drawn black and white.
    pub range: [f32; 2],
}

impl Default for ImageStyle {
    fn default() -> Self {
        Self { on: false, opacity: 1.0, auto: true, range: [0.0, 255.0] }
    }
}

/// What the camera shows this frame.
pub struct View {
    pub mvp: [[f32; 4]; 4],
    /// Visible store µm.
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub um_per_px: f32,
    pub timepoint: usize,
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    mvp: [[f32; 4]; 4],
    rigid: [f32; 4],
    style: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Quad {
    /// Volume µm and chunk texels, `[x0, y0, x1, y1]`.
    um: [f32; 4],
    texels: [f32; 4],
}

struct Chunk {
    bind_group: wgpu::BindGroup,
    histogram: Box<[u32; 256]>,
    used: u64,
}

pub struct ImageLayer {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    chunk_layout: wgpu::BindGroupLayout,
    quads: wgpu::Buffer,
    /// The chunk behind each quad of this frame.
    draws: Vec<Key>,
    volume: Option<ImageVolume>,
    chunks: HashMap<Key, Chunk>,
    /// Chunks that could not be read (not asked for again), and the last reason.
    failed: HashSet<Key>,
    pub error: Option<String>,
    frame: u64,
    /// Visible chunks at the wanted level still to come.
    pub loading: usize,
    /// When the view last lacked a chunk, and how long completing it took (ms).
    waiting: Option<Instant>,
    pub load_ms: f64,
}

impl ImageLayer {
    pub fn new(device: &wgpu::Device, surface_format: wgpu::TextureFormat) -> Self {
        let layout = |label, visibility, ty| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[wgpu::BindGroupLayoutEntry { binding: 0, visibility, ty, count: None }],
            })
        };
        let uniform_layout = layout(
            "Image Uniform Layout",
            wgpu::ShaderStages::VERTEX_FRAGMENT,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        );
        let chunk_layout = layout(
            "Image Chunk Layout",
            wgpu::ShaderStages::FRAGMENT,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        );
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Image Uniform"),
            size: std::mem::size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Image Uniform"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() }],
        });
        Self {
            pipeline: create_pipeline(device, surface_format, &[Some(&uniform_layout), Some(&chunk_layout)]),
            uniform_buffer,
            uniform_group,
            chunk_layout,
            quads: quad_buffer(device, 64),
            draws: vec![],
            volume: None,
            chunks: HashMap::new(),
            failed: HashSet::new(),
            error: None,
            frame: 0,
            loading: 0,
            waiting: None,
            load_ms: 0.0,
        }
    }

    pub fn volume(&self) -> Option<&ImageVolume> {
        self.volume.as_ref()
    }

    /// Replaces the volume and drops everything cached from the previous one.
    pub fn set_volume(&mut self, volume: Option<ImageVolume>) {
        self.volume = volume;
        self.chunks.clear();
        self.failed.clear();
        self.draws.clear();
        self.error = None;
        self.loading = 0;
    }

    /// Takes in loaded chunks, asks for the ones this view needs, and lays out the quads.
    /// Auto contrast writes the range it chose into `style`.
    pub fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, view: &View, style: &mut ImageStyle) {
        self.draws.clear();
        self.loading = 0;
        self.frame += 1;
        let Some(volume) = self.volume.as_ref() else { return };
        let levels = &volume.pyramid.levels;
        for (key, pixels) in volume.pyramid.loaded() {
            match pixels {
                Ok(p) => {
                    let bind_group = upload(device, queue, &self.chunk_layout, levels[key.level].chunk, &p.data);
                    self.chunks.insert(key, Chunk { bind_group, histogram: p.histogram, used: self.frame });
                }
                Err(e) => {
                    log::warn!("image chunk {key:?}: {e}");
                    self.failed.insert(key);
                    self.error = Some(e);
                }
            }
        }
        let shown = if style.on { volume.frame(view.timepoint) } else { None };
        let Some((t, exact)) = shown else {
            volume.pyramid.request(vec![]);
            return;
        };

        // The view's corners in volume µm; the box around them covers the slight rotation.
        let rigid = &volume.entry.store_to_volume;
        let corners = [[view.min[0], view.min[1]], [view.max[0], view.min[1]], [view.min[0], view.max[1]], [view.max[0], view.max[1]]]
            .map(|[x, y]| rigid.store_to_volume([x as f64, y as f64]));
        let min = [0, 1].map(|i| corners.iter().map(|c| c[i]).fold(f64::INFINITY, f64::min));
        let max = [0, 1].map(|i| corners.iter().map(|c| c[i]).fold(f64::NEG_INFINITY, f64::max));

        let level = pick_level(levels, view.um_per_px as f64);
        let coarsest = levels.len() - 1;
        let visible = levels[level].chunks_in(min, max);

        // Most urgent first: something for the whole view, the view itself, the frames next to
        // it, then the coarsest level of every frame. Beyond the cache size the rest waits.
        let keys = |level: usize, t: usize, chunks: &[[u64; 2]]| {
            chunks.iter().map(move |&chunk| Key { level, t, chunk }).collect::<Vec<_>>()
        };
        let mut fine = keys(level, t, &visible);
        for n in volume.neighbours(view.timepoint) {
            fine.extend(keys(level, n, &visible));
        }
        fine.truncate(CACHE);
        let overview = levels[coarsest].chunks_in([f64::NEG_INFINITY; 2], [f64::INFINITY; 2]);
        let mut wanted = keys(coarsest, t, &overview);
        wanted.extend(fine);
        wanted.extend(volume.all_frames().flat_map(|t| keys(coarsest, t, &overview)));
        for key in &wanted {
            if let Some(c) = self.chunks.get_mut(key) {
                c.used = self.frame;
            }
        }
        wanted.retain(|k| !self.chunks.contains_key(k) && !self.failed.contains(k));
        volume.pyramid.request(wanted);

        // One quad per visible chunk: the chunk itself, or until it is in, its part of the
        // finest coarser one that is.
        let mut quads = vec![];
        let mut histogram = [0u64; 256];
        for &chunk in &visible {
            let um = levels[level].chunk_um(chunk);
            let centre = [(um[0] + um[2]) / 2.0, (um[1] + um[3]) / 2.0];
            let found = (level..levels.len()).find_map(|l| {
                let chunk = if l == level { chunk } else { *levels[l].chunks_in(centre, centre).first()? };
                let key = Key { level: l, t, chunk };
                self.chunks.get(&key).map(|c| (key, c))
            });
            if found.as_ref().is_none_or(|(k, _)| k.level != level) && !self.failed.contains(&Key { level, t, chunk }) {
                self.loading += 1;
            }
            let Some((key, c)) = found else { continue };
            let from = &levels[key.level];
            let o = from.chunk_um(key.chunk);
            let texel = |v: f64, i: usize| ((v - o[i]) / from.um_per_px) as f32;
            quads.push(Quad {
                um: um.map(|v| v as f32),
                texels: [texel(um[0], 0), texel(um[1], 1), texel(um[2], 0), texel(um[3], 1)],
            });
            self.draws.push(key);
            for (sum, n) in histogram.iter_mut().zip(c.histogram.iter()) {
                *sum += *n as u64;
            }
        }
        if self.loading > 0 {
            self.waiting.get_or_insert_with(Instant::now);
        } else if let Some(since) = self.waiting.take() {
            self.load_ms = since.elapsed().as_secs_f64() * 1000.0;
            log::debug!("image complete: timepoint {}, level {level}, {} chunks, {:.0} ms", view.timepoint, quads.len(), self.load_ms);
        }
        // ponytail: whole chunks count, so at high zoom the range is that of ~8 mm around the
        // view; sample the visible pixels instead if that reads flat on the full-resolution volume
        if let (true, 0, Some(range)) = (style.auto, self.loading, percentiles(&histogram)) {
            style.range = range;
        }

        if quads.len() as u64 * QUAD_SIZE > self.quads.size() {
            self.quads = quad_buffer(device, quads.len() * 2);
        }
        queue.write_buffer(&self.quads, 0, bytemuck::cast_slice(&quads));
        let (s, c) = rigid.theta_deg.to_radians().sin_cos();
        let uniform = Uniform {
            mvp: view.mvp,
            rigid: [c as f32, s as f32, rigid.tx_um as f32, rigid.ty_um as f32],
            style: [style.range[0] / 255.0, style.range[1] / 255.0, style.opacity * if exact { 1.0 } else { STAND_IN }, 0.0],
        };
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniform));
        self.evict(coarsest);
    }

    /// Drops the longest unused chunks beyond [`CACHE`].
    fn evict(&mut self, coarsest: usize) {
        let mut fine: Vec<(u64, Key)> =
            self.chunks.iter().filter(|(k, _)| k.level != coarsest).map(|(k, c)| (c.used, *k)).collect();
        if fine.len() > CACHE {
            fine.sort_unstable_by_key(|(used, _)| *used);
            for (_, key) in &fine[..fine.len() - CACHE] {
                // the chunks drawn this frame are the most recently used ones, at most CACHE
                if !self.draws.contains(key) {
                    self.chunks.remove(key);
                }
            }
        }
    }

    pub fn render<'rpass>(&'rpass self, pass: &mut wgpu::RenderPass<'rpass>) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.uniform_group, &[]);
        pass.set_vertex_buffer(0, self.quads.slice(..));
        for (i, key) in self.draws.iter().enumerate() {
            if let Some(chunk) = self.chunks.get(key) {
                pass.set_bind_group(1, &chunk.bind_group, &[]);
                pass.draw(0..4, i as u32..i as u32 + 1);
            }
        }
    }
}

/// 1st and 99th percentile of the pixels with data (bin 0 is no data).
fn percentiles(histogram: &[u64; 256]) -> Option<[f32; 2]> {
    let total: u64 = histogram[1..].iter().sum();
    if total == 0 {
        return None;
    }
    let at = |q: f64| {
        let mut left = (total as f64 * q) as u64;
        for (v, n) in histogram.iter().enumerate().skip(1) {
            if *n > left {
                return v as f32;
            }
            left -= n;
        }
        255.0
    };
    Some([at(0.01), at(0.99)])
}

const QUAD_SIZE: u64 = std::mem::size_of::<Quad>() as u64;

fn quad_buffer(device: &wgpu::Device, n: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Image Quads"),
        size: n as u64 * QUAD_SIZE,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    size: [u64; 2],
    data: &[u8],
) -> wgpu::BindGroup {
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("Image Chunk"),
            size: wgpu::Extent3d { width: size[0] as u32, height: size[1] as u32, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        data,
    );
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Image Chunk"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
        }],
    })
}

fn create_pipeline(
    device: &wgpu::Device,
    surface_format: wgpu::TextureFormat,
    layouts: &[Option<&wgpu::BindGroupLayout>],
) -> wgpu::RenderPipeline {
    const ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("image.wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shader/image.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: layouts,
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Image"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex_main"),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: QUAD_SIZE,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &ATTRIBUTES,
            }],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
        // the pass has a depth buffer; like the graph, the image neither tests nor writes it
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: surface_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::percentiles;

    #[test]
    fn contrast_ignores_no_data_and_outliers() {
        let mut h = [0u64; 256];
        (h[0], h[5], h[100], h[200], h[250]) = (1_000_000, 5, 500, 490, 5);
        assert_eq!(percentiles(&h), Some([100.0, 200.0]));
        assert_eq!(percentiles(&[0; 256]), None);
    }
}
