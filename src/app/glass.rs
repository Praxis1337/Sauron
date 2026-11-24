//! Liquid Glass, drawn on the GPU.
//!
//! BeauCold paints its own backdrop (a built-in picture, or one the person
//! chooses), so glass never needs to read back the frame: every glass panel
//! samples the same backdrop texture directly. When the backdrop changes it
//! is uploaded once with a mip pyramid (each level half the size of the one
//! before); panels sample a high level of it for the frosted blur, bend it
//! near their edges like a lens (refraction), split the colours slightly at
//! the rim (dispersion), and catch a specular highlight from the top left.
//!
//! On the CPU renderer (no usable GPU) shaders don't run: the plain
//! translucent panel drawn beneath each glass panel shows instead.
use super::Msg;
use iced::widget::shader::{self, Viewport};
use iced::{mouse, wgpu, Color, Rectangle};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

/// The picture behind everything, as RGBA8 (sRGB) pixels.
pub struct Backdrop {
    /// Changes whenever the picture does, so the GPU copy is replaced.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Backdrop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Backdrop({}, {}x{})", self.id, self.width, self.height)
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Backdrop {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            rgba,
        }
    }

    /// The built-in backdrop: warm sunlit pastel mesh in light mode, and
    /// deep midnight aurora in dark mode.
    pub fn built_in(dark: bool) -> Self {
        let (w, h) = (1600u32, 1000u32);
        let base = if dark {
            [0.06, 0.05, 0.14]
        } else {
            [0.973, 0.872, 0.792]
        };
        // (x, y, radius, colour), positions as fractions of the size.
        let lights: [(f32, f32, f32, [f32; 3]); 5] = if dark {
            [
                (0.16, 0.18, 0.54, [0.30, 0.24, 0.72]),
                (0.86, 0.24, 0.50, [0.16, 0.38, 0.66]),
                (0.60, 0.90, 0.50, [0.12, 0.45, 0.42]),
                (0.28, 0.80, 0.42, [0.44, 0.30, 0.20]),
                (0.74, 0.56, 0.44, [0.26, 0.18, 0.46]),
            ]
        } else {
            [
                (0.13, 0.14, 0.62, [1.00, 0.73, 0.60]),
                (0.87, 0.24, 0.60, [0.68, 0.86, 1.00]),
                (0.58, 0.92, 0.56, [0.74, 0.93, 0.84]),
                (0.27, 0.78, 0.50, [1.00, 0.92, 0.69]),
                (0.76, 0.56, 0.48, [0.89, 0.95, 1.00]),
            ]
        };
        let strength = if dark { 0.62 } else { 0.88 };
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
                let mut c = base;
                for (lx, ly, r, col) in lights {
                    let dx = (fx - lx) * (w as f32 / h as f32);
                    let dy = fy - ly;
                    let t = (1. - (dx * dx + dy * dy).sqrt() / r).max(0.);
                    let t = t * t * (3. - 2. * t) * strength;
                    for i in 0..3 {
                        c[i] += (col[i] - c[i]) * t;
                    }
                }
                rgba.extend(c.iter().map(|v| (v.clamp(0., 1.) * 255.) as u8));
                rgba.push(255);
            }
        }
        Self::new(w, h, rgba)
    }
}

/// Precomputed 4x-supersampled Euclidean signed distance field, smooth bevel
/// normals, and contact shadow for a Liquid Glass page heading.
pub struct TitleMask {
    pub id: u64,
    pub tex_w: u32,
    pub tex_h: u32,
    pub logical_w: f32,
    pub logical_h: f32,
    /// `[nx * 0.5 + 0.5, ny * 0.5 + 0.5, shadow_alpha, encoded_sd]` per texel.
    pub rgba: Vec<u8>,
    /// Pre-built CPU fallback handles (light, dark), shrunk slightly inside the
    /// glyph interior so GPU `coverage == 1.0` completely replaces them.
    pub cpu_handles: [iced::widget::image::Handle; 2],
}

impl std::fmt::Debug for TitleMask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TitleMask({}, {}x{})", self.id, self.tex_w, self.tex_h)
    }
}

/// Signed distance range in logical pixels mapped into `[0, 1]` of `mask.a`.
const TITLE_SD_RANGE: f32 = 8.0;

/// Exact 1D squared Euclidean distance transform (Felzenszwalb & Huttenlocher).
fn edt_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32], n: usize) {
    if n == 0 {
        return;
    }
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        let fq = f[q] + (q * q) as f32;
        let mut s;
        loop {
            let vk = v[k];
            let fvk = f[vk] + (vk * vk) as f32;
            s = (fq - fvk) / (2.0 * (q as f32 - vk as f32));
            if s > z[k] || k == 0 {
                break;
            }
            k -= 1;
        }
        if s <= z[k] {
            v[0] = q;
            z[1] = f32::INFINITY;
        } else {
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f32::INFINITY;
        }
    }
    k = 0;
    for (q, out) in d.iter_mut().enumerate().take(n) {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let dx = q as f32 - v[k] as f32;
        *out = dx * dx + f[v[k]];
    }
}

fn edt_2d(grid: &mut [f32], w: usize, h: usize) {
    let max_dim = w.max(h);
    let mut f = vec![0.0f32; max_dim];
    let mut d = vec![0.0f32; max_dim];
    let mut v = vec![0usize; max_dim];
    let mut z = vec![0.0f32; max_dim + 1];
    for x in 0..w {
        for y in 0..h {
            f[y] = grid[y * w + x];
        }
        edt_1d(&f[..h], &mut d[..h], &mut v, &mut z, h);
        for y in 0..h {
            grid[y * w + x] = d[y];
        }
    }
    for y in 0..h {
        let row = &mut grid[y * w..(y + 1) * w];
        f[..w].copy_from_slice(row);
        edt_1d(&f[..w], &mut d[..w], &mut v, &mut z, w);
        row.copy_from_slice(&d[..w]);
    }
}

fn box_blur(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![0.0f32; w * h];
    let mut out = vec![0.0f32; w * h];
    let r = radius as isize;
    let norm = 1.0 / (2 * radius + 1) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            for dx in -r..=r {
                let sx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                sum += src[y * w + sx];
            }
            tmp[y * w + x] = sum * norm;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            for dy in -r..=r {
                let sy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                sum += tmp[sy * w + x];
            }
            out[y * w + x] = sum * norm;
        }
    }
    out
}

impl TitleMask {
    pub fn cached(label: &'static str) -> Arc<Self> {
        use std::collections::HashMap;
        use std::sync::{Mutex, OnceLock};
        static CACHE: OnceLock<Mutex<HashMap<&'static str, Arc<TitleMask>>>> = OnceLock::new();
        let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(existing) = map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(label)
            .cloned()
        {
            return existing;
        }
        let built = Arc::new(Self::build(label));
        map.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(label, Arc::clone(&built));
        built
    }

    fn build(label: &'static str) -> Self {
        use iced::advanced::graphics::text::{cosmic_text, font_system};
        const SS: usize = 4;
        const FONT_PX: f32 = 31.0;
        const LINE_PX: f32 = 38.0;
        const PAD_L: usize = 4;
        const PAD_R: usize = 8;
        const PAD_T: usize = 3;
        const PAD_B: usize = 7;

        let cov_w;
        let cov_h = ((LINE_PX as usize) + PAD_T + PAD_B) * SS;
        let mut cov;
        {
            let mut guard = font_system().write().unwrap_or_else(|e| e.into_inner());
            let fs = guard.raw();
            let mut swash = cosmic_text::SwashCache::new();
            let metrics = cosmic_text::Metrics::new(FONT_PX * SS as f32, LINE_PX * SS as f32);
            let mut buffer = cosmic_text::Buffer::new(fs, metrics);
            buffer.set_size(fs, Some(2400.0), Some(cov_h as f32));
            let attrs = cosmic_text::Attrs::new()
                .family(cosmic_text::Family::Name(crate::theme::choose_fonts()))
                .weight(cosmic_text::Weight::BOLD);
            buffer.set_text(fs, label, &attrs, cosmic_text::Shaping::Advanced, None);
            buffer.shape_until_scroll(fs, false);

            let text_w = buffer
                .layout_runs()
                .map(|r| r.line_w.ceil() as usize)
                .max()
                .unwrap_or(80 * SS);
            cov_w = text_w + (PAD_L + PAD_R) * SS;
            cov = vec![0.0f32; cov_w * cov_h];
            let ox = (PAD_L * SS) as i32;
            let oy = (PAD_T * SS) as i32;
            buffer.draw(
                fs,
                &mut swash,
                cosmic_text::Color::rgba(255, 255, 255, 255),
                |x, y, w, h, color| {
                    let a = f32::from(color.a()) / 255.0;
                    if a <= 0.0 {
                        return;
                    }
                    for dy in 0..h as i32 {
                        let py = y + dy + oy;
                        if py < 0 || py >= cov_h as i32 {
                            continue;
                        }
                        for dx in 0..w as i32 {
                            let px = x + dx + ox;
                            if px < 0 || px >= cov_w as i32 {
                                continue;
                            }
                            let slot = &mut cov[py as usize * cov_w + px as usize];
                            if a > *slot {
                                *slot = a;
                            }
                        }
                    }
                },
            );
        }

        // Exact subpixel signed distance field (in logical pixels: 1/SS per texel).
        const INF: f32 = 1e12;
        let n = cov_w * cov_h;
        let mut outside = vec![INF; n];
        let mut inside = vec![INF; n];
        for (i, &a) in cov.iter().enumerate() {
            if a >= 1.0 {
                outside[i] = 0.0;
            } else if a <= 0.0 {
                inside[i] = 0.0;
            } else {
                let d_out = (0.5 - a).max(0.0);
                let d_in = (a - 0.5).max(0.0);
                outside[i] = d_out * d_out;
                inside[i] = d_in * d_in;
            }
        }
        edt_2d(&mut outside, cov_w, cov_h);
        edt_2d(&mut inside, cov_w, cov_h);

        let inv_ss = 1.0 / SS as f32;
        let mut sd = vec![0.0f32; n];
        for i in 0..n {
            let d = if cov[i] > 0.5 {
                -(inside[i].sqrt() - 0.5).max(0.0)
            } else if cov[i] < 0.5 {
                (outside[i].sqrt() - 0.5).max(0.0)
            } else {
                0.0
            };
            sd[i] = d * inv_ss;
        }

        // Smooth distance slightly purely for analytical surface normals so curved
        // strokes (`S`, `e`, `g`, `o`) catch light with zero raster stair-stepping.
        let smooth_sd = box_blur(&box_blur(&sd, cov_w, cov_h, 2), cov_w, cov_h, 2);

        // Soft contact shadow offset by (0.6, 2.3) logical px, blurred ~3 logical px.
        let sx_off = (0.6 * SS as f32).round() as isize;
        let sy_off = (2.3 * SS as f32).round() as isize;
        let mut shadow_seed = vec![0.0f32; n];
        for y in 0..cov_h {
            for x in 0..cov_w {
                let sy = y as isize - sy_off;
                let sx = x as isize - sx_off;
                if sx >= 0 && sx < cov_w as isize && sy >= 0 && sy < cov_h as isize {
                    shadow_seed[y * cov_w + x] = cov[sy as usize * cov_w + sx as usize];
                }
            }
        }
        let shadow = box_blur(
            &box_blur(&shadow_seed, cov_w, cov_h, 3 * SS),
            cov_w,
            cov_h,
            2 * SS,
        );

        let mut rgba = Vec::with_capacity(n * 4);
        let mut cpu_light = Vec::with_capacity(n * 4);
        let mut cpu_dark = Vec::with_capacity(n * 4);

        for y in 0..cov_h {
            for x in 0..cov_w {
                let idx = y * cov_w + x;
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(cov_w - 1);
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(cov_h - 1);
                let gx = smooth_sd[y * cov_w + xp] - smooth_sd[y * cov_w + xm];
                let gy = smooth_sd[yp * cov_w + x] - smooth_sd[ym * cov_w + x];
                let len = (gx * gx + gy * gy).sqrt().max(1e-5);
                let (nx, ny) = if gx.abs() + gy.abs() < 1e-6 {
                    (0.0, -1.0)
                } else {
                    (gx / len, gy / len)
                };
                let d = sd[idx];
                let enc_sd = (0.5 - d / TITLE_SD_RANGE).clamp(0.0, 1.0);
                rgba.push(((nx * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push(((ny * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push((shadow[idx].clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push((enc_sd * 255.0).round() as u8);

                // CPU fallback: eroded by 0.6 logical px so on GPU `coverage == 1`
                // completely covers it with zero fringe.
                let cpu_a = ((0.0 - (d + 0.6) * 2.5).clamp(0.0, 1.0) * 235.0).round() as u8;
                cpu_light.extend_from_slice(&[38, 32, 28, cpu_a]);
                cpu_dark.extend_from_slice(&[245, 244, 252, cpu_a]);
            }
        }

        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            tex_w: cov_w as u32,
            tex_h: cov_h as u32,
            logical_w: cov_w as f32 / SS as f32,
            logical_h: cov_h as f32 / SS as f32,
            rgba,
            cpu_handles: [
                iced::widget::image::Handle::from_rgba(cov_w as u32, cov_h as u32, cpu_light),
                iced::widget::image::Handle::from_rgba(cov_w as u32, cov_h as u32, cpu_dark),
            ],
        }
    }
}

/// Draws the backdrop, filling the area it's given (cover-fit to the window).
pub struct BackdropView(pub Arc<Backdrop>);

/// A glass panel: fills the area it's given with frosted, lensed backdrop
/// (the one the backdrop view uploaded this frame).
pub struct Pane {
    /// Corner radius, logical pixels.
    pub radius: f32,
    /// Colour laid over the frosted backdrop (its alpha is how much).
    pub tint: Color,
    pub dark: bool,
}

/// A Liquid Glass page heading (`Monitor`, `Vault`, `Settings`).
pub struct Title {
    pub mask: Arc<TitleMask>,
    pub dark: bool,
}

impl shader::Program<Msg> for BackdropView {
    type State = ();
    type Primitive = Primitive;

    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Primitive {
        Primitive {
            backdrop: Some(Arc::clone(&self.0)),
            kind: Kind::Backdrop,
            slot: AtomicU32::new(u32::MAX),
        }
    }
}

impl shader::Program<Msg> for Pane {
    type State = ();
    type Primitive = Primitive;

    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Primitive {
        Primitive {
            backdrop: None,
            kind: Kind::Glass {
                radius: self.radius,
                tint: self.tint,
                dark: self.dark,
            },
            slot: AtomicU32::new(u32::MAX),
        }
    }
}

impl shader::Program<Msg> for Title {
    type State = ();
    type Primitive = Primitive;

    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Primitive {
        Primitive {
            backdrop: None,
            kind: Kind::Title {
                mask: Arc::clone(&self.mask),
                dark: self.dark,
            },
            slot: AtomicU32::new(u32::MAX),
        }
    }
}

#[derive(Debug, Clone)]
enum Kind {
    Backdrop,
    Glass {
        radius: f32,
        tint: Color,
        dark: bool,
    },
    Title {
        mask: Arc<TitleMask>,
        dark: bool,
    },
}

#[derive(Debug)]
pub struct Primitive {
    /// The backdrop view carries the picture; panels use what it uploaded.
    backdrop: Option<Arc<Backdrop>>,
    kind: Kind,
    /// Its uniform slot this frame, set while preparing.
    slot: AtomicU32,
}

/// One panel's numbers for the shader (five vec4s).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Uniform {
    /// x, y, width, height in physical pixels.
    rect: [f32; 4],
    /// window width, height (physical), scale factor, 1 when the output
    /// needs sRGB encoding (a non-sRGB surface).
    window: [f32; 4],
    /// Tint, linear RGB, and its amount.
    tint: [f32; 4],
    /// corner radius px, blur level, bevel px, dark (0/1).
    params: [f32; 4],
    /// Where the backdrop is drawn: offset x, y and size w, h (physical).
    cover: [f32; 4],
}

impl Uniform {
    fn bytes(&self) -> [u8; 80] {
        let mut out = [0u8; 80];
        let all = [self.rect, self.window, self.tint, self.params, self.cover];
        for (i, v) in all.iter().flatten().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
        }
        out
    }
}

pub struct Pipeline {
    backdrop: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    title: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    dummy_mask: wgpu::TextureView,
    /// The backdrop on the GPU: its id, texture view (all levels), levels.
    texture: Option<(u64, wgpu::Texture, wgpu::TextureView, u32, u32, u32)>,
    /// Cached GPU textures & bind groups for Liquid Glass headings, keyed by `TitleMask::id`.
    titles:
        std::collections::HashMap<u64, (wgpu::Texture, wgpu::TextureView, Option<wgpu::BindGroup>)>,
    uniforms: Vec<Uniform>,
    buffer: wgpu::Buffer,
    capacity: usize,
    stride: u64,
    bind_group: Option<wgpu::BindGroup>,
    mips: MipMaker,
    /// The window's surface stores colours as they are, so the shader
    /// encodes its (linear) results itself.
    encode: f32,
}

const SHADER: &str = include_str!("glass.wgsl");

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glass"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(80),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let make = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("glass"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glass"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glass dummy mask"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &dummy_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[128, 0, 0, 0],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let dummy_mask = dummy_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let stride = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(80);
        let capacity = 32;
        Self {
            backdrop: make("fs_backdrop"),
            glass: make("fs_glass"),
            title: make("fs_title"),
            layout,
            sampler,
            dummy_mask,
            texture: None,
            titles: std::collections::HashMap::new(),
            uniforms: Vec::new(),
            buffer: uniform_buffer(device, stride, capacity),
            capacity,
            stride,
            bind_group: None,
            mips: MipMaker::new(device),
            encode: if format.is_srgb() { 0. } else { 1. },
        }
    }

    fn trim(&mut self) {
        self.uniforms.clear();
    }
}

fn uniform_buffer(device: &wgpu::Device, stride: u64, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("glass uniforms"),
        size: stride * capacity as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Pipeline {
    /// Upload `b` (once per backdrop) with its blur pyramid.
    fn ensure_texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, b: &Backdrop) {
        if self.texture.as_ref().is_some_and(|t| t.0 == b.id) {
            return;
        }
        // The same size (a video's next frame): reuse the texture.
        if let Some(t) = self
            .texture
            .as_mut()
            .filter(|t| t.4 == b.width && t.5 == b.height)
        {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t.1,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &b.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * b.width),
                    rows_per_image: Some(b.height),
                },
                wgpu::Extent3d {
                    width: b.width,
                    height: b.height,
                    depth_or_array_layers: 1,
                },
            );
            self.mips.generate(device, queue, &t.1, t.3);
            t.0 = b.id;
            return;
        }
        let levels = 32 - b.width.max(b.height).max(1).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("backdrop"),
            size: wgpu::Extent3d {
                width: b.width,
                height: b.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &b.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * b.width),
                rows_per_image: Some(b.height),
            },
            wgpu::Extent3d {
                width: b.width,
                height: b.height,
                depth_or_array_layers: 1,
            },
        );
        self.mips.generate(device, queue, &texture, levels);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.texture = Some((b.id, texture, view, levels, b.width, b.height));
        self.invalidate_binds();
    }

    fn invalidate_binds(&mut self) {
        self.bind_group = None;
        for entry in self.titles.values_mut() {
            entry.2 = None;
        }
    }

    fn make_bind_group(
        &self,
        device: &wgpu::Device,
        backdrop_view: &wgpu::TextureView,
        mask_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(80),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(backdrop_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(mask_view),
                },
            ],
        })
    }

    fn bind_group(&mut self, device: &wgpu::Device) {
        if self.bind_group.is_some() {
            return;
        }
        let Some((_, _, view, ..)) = &self.texture else {
            return;
        };
        self.bind_group = Some(self.make_bind_group(device, view, &self.dummy_mask));
    }

    fn ensure_title(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mask: &TitleMask) {
        self.titles.entry(mask.id).or_insert_with(|| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("glass title"),
                size: wgpu::Extent3d {
                    width: mask.tex_w,
                    height: mask.tex_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &mask.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * mask.tex_w),
                    rows_per_image: Some(mask.tex_h),
                },
                wgpu::Extent3d {
                    width: mask.tex_w,
                    height: mask.tex_h,
                    depth_or_array_layers: 1,
                },
            );
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (tex, view, None)
        });
        let Some((_, _, backdrop_view, ..)) = &self.texture else {
            return;
        };
        let needs_bg = self
            .titles
            .get(&mask.id)
            .is_some_and(|(_, _, bg)| bg.is_none());
        if needs_bg {
            let mask_view = &self.titles[&mask.id].1;
            let bg = self.make_bind_group(device, backdrop_view, mask_view);
            if let Some(entry) = self.titles.get_mut(&mask.id) {
                entry.2 = Some(bg);
            }
        }
    }
}

impl shader::Primitive for Primitive {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        if let Some(backdrop) = &self.backdrop {
            pipeline.ensure_texture(device, queue, backdrop);
        }
        let Some((levels, tw, th)) = pipeline.texture.as_ref().map(|t| (t.3, t.4, t.5)) else {
            return;
        };
        let scale = viewport.scale_factor();
        let size = viewport.physical_size();
        let (ww, wh) = (size.width as f32, size.height as f32);
        // Cover the window, centred.
        let fit = (ww / tw as f32).max(wh / th as f32);
        let (cw, ch) = (tw as f32 * fit, th as f32 * fit);
        let cover = [(ww - cw) / 2., (wh - ch) / 2., cw, ch];
        let rect = [
            bounds.x * scale,
            bounds.y * scale,
            bounds.width * scale,
            bounds.height * scale,
        ];
        let uniform = match &self.kind {
            Kind::Backdrop => Uniform {
                rect,
                window: [ww, wh, scale, pipeline.encode],
                cover,
                ..Default::default()
            },
            Kind::Glass { radius, tint, dark } => {
                // Blur about 22 logical pixels, in backdrop texels.
                let texels = 22. * scale / fit;
                let lod = texels.max(1.).log2().min(levels as f32 - 1.);
                let t = tint.into_linear();
                Uniform {
                    rect,
                    window: [ww, wh, scale, pipeline.encode],
                    tint: [t[0], t[1], t[2], tint.a],
                    params: [
                        *radius * scale,
                        lod,
                        14. * scale,
                        if *dark { 1. } else { 0. },
                    ],
                    cover,
                }
            }
            Kind::Title { dark, .. } => {
                let texels = 12. * scale / fit;
                let lod = texels.max(1.).log2().min(levels as f32 - 1.);
                Uniform {
                    rect,
                    window: [ww, wh, scale, pipeline.encode],
                    tint: [TITLE_SD_RANGE, 0., 0., 0.],
                    params: [0., lod, 3.2 * scale, if *dark { 1. } else { 0. }],
                    cover,
                }
            }
        };
        let slot = pipeline.uniforms.len();
        pipeline.uniforms.push(uniform);
        self.slot.store(slot as u32, Ordering::Relaxed);
        if pipeline.uniforms.len() > pipeline.capacity {
            // Grow, then rewrite every slot of this frame into the new buffer.
            pipeline.capacity = pipeline.uniforms.len().next_power_of_two();
            pipeline.buffer = uniform_buffer(device, pipeline.stride, pipeline.capacity);
            pipeline.invalidate_binds();
            for (i, u) in pipeline.uniforms.iter().enumerate() {
                queue.write_buffer(&pipeline.buffer, i as u64 * pipeline.stride, &u.bytes());
            }
        } else {
            queue.write_buffer(
                &pipeline.buffer,
                slot as u64 * pipeline.stride,
                &uniform.bytes(),
            );
        }
        pipeline.bind_group(device);
        if let Kind::Title { mask, .. } = &self.kind {
            pipeline.ensure_title(device, queue, mask);
        }
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let slot = self.slot.load(Ordering::Relaxed);
        if slot == u32::MAX {
            return true;
        }
        let offset = (u64::from(slot) * pipeline.stride) as u32;
        match &self.kind {
            Kind::Backdrop => {
                let Some(bg) = &pipeline.bind_group else {
                    return true;
                };
                pass.set_pipeline(&pipeline.backdrop);
                pass.set_bind_group(0, bg, &[offset]);
            }
            Kind::Glass { .. } => {
                let Some(bg) = &pipeline.bind_group else {
                    return true;
                };
                pass.set_pipeline(&pipeline.glass);
                pass.set_bind_group(0, bg, &[offset]);
            }
            Kind::Title { mask, .. } => {
                let Some((_, _, Some(bg))) = pipeline.titles.get(&mask.id) else {
                    return true;
                };
                pass.set_pipeline(&pipeline.title);
                pass.set_bind_group(0, bg, &[offset]);
            }
        }
        pass.draw(0..3, 0..1);
        true
    }
}

/// Builds the blur pyramid: each level is the one above, halved.
struct MipMaker {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

const MIP_SHADER: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Out;
    o.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    o.uv = uv;
    return o;
}
@fragment fn fs(o: Out) -> @location(0) vec4<f32> {
    return textureSampleLevel(src, samp, o.uv, 0.0);
}
"#;

impl MipMaker {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glass mips"),
            source: wgpu::ShaderSource::Wgsl(MIP_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass mips"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass mips"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glass mips"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glass mips"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            sampler,
        }
    }

    fn generate(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        levels: u32,
    ) {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("glass mips"),
        });
        let view = |level: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        for level in 1..levels {
            let (src, dst) = (view(level - 1), view(level));
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glass mips"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glass mips"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
    }
}

use crate::theme::Colors;
use iced::widget::{container, shader as shader_widget, Stack};
use iced::{Element, Length, Shadow, Theme, Vector};

/// The plain look under the glass: what shows when there's no GPU (the
/// shader then draws nothing), and the panel's soft drop shadow either way.
fn fallback(k: Colors, radius: f32, tint: Option<Color>) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(
            tint.unwrap_or(if k.dark {
                Color::from_rgba8(28, 26, 42, 0.72)
            } else {
                Color::from_rgba(1., 1., 1., 0.56)
            })
            .into(),
        ),
        border: iced::Border {
            color: if k.dark {
                Color::from_rgba(1., 1., 1., 0.18)
            } else {
                Color::from_rgba(1., 1., 1., 0.78)
            },
            width: 1.,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: if k.dark {
                Color::from_rgba(0.02, 0.01, 0.08, 0.42)
            } else {
                Color::from_rgba(0.31, 0.16, 0.08, 0.12)
            },
            offset: Vector::new(0., 10.),
            blur_radius: 28.,
        },
        ..Default::default()
    }
}

/// `content` on a glass panel with corners of `radius`. `tint` colours the
/// glass (an alert, a selection); `None` is plain glass.
pub fn panel<'a>(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    // Frosted enough that text keeps its contrast over any picture.
    let glass_tint = tint.unwrap_or(if k.dark {
        Color::from_rgba8(22, 20, 38, 0.56)
    } else {
        Color::from_rgba(1., 1., 1., 0.52)
    });
    Stack::new()
        .push(content)
        .push_under(
            shader_widget(Pane {
                radius,
                tint: glass_tint,
                dark: k.dark,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .push_under(
            container(iced::widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(fallback(k, radius, tint)),
        )
        .into()
}

/// The whole-window backdrop: the picture (drawn on the CPU too) with the
/// GPU copy over it, which also feeds every glass panel.
pub fn backdrop<'a>(
    picture: &Arc<Backdrop>,
    handle: &iced::widget::image::Handle,
) -> Element<'a, Msg> {
    Stack::new()
        .push(
            iced::widget::image(handle.clone())
                .content_fit(iced::ContentFit::Cover)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .push(
            shader_widget(BackdropView(Arc::clone(picture)))
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .into()
}

impl Backdrop {
    /// For the CPU renderer's copy of the picture.
    pub fn handle(&self) -> iced::widget::image::Handle {
        iced::widget::image::Handle::from_rgba(self.width, self.height, self.rgba.clone())
    }
}

/// A floating glass row or tile directly over the backdrop (lighter shadow
/// than a full sheet).
pub fn tile<'a>(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    let glass_tint = tint.unwrap_or(if k.dark {
        Color::from_rgba8(24, 22, 40, 0.56)
    } else {
        Color::from_rgba(1., 1., 1., 0.58)
    });
    let row_fallback = move |_: &Theme| container::Style {
        background: Some(glass_tint.into()),
        border: iced::Border {
            color: if k.dark {
                Color::from_rgba(1., 1., 1., 0.14)
            } else {
                Color::from_rgba(1., 1., 1., 0.80)
            },
            width: 1.,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: if k.dark {
                Color::from_rgba(0., 0., 0., 0.24)
            } else {
                Color::from_rgba(0.31, 0.16, 0.08, 0.06)
            },
            offset: Vector::new(0., 2.),
            blur_radius: 8.,
        },
        ..Default::default()
    };
    Stack::new()
        .push(content)
        .push_under(
            shader_widget(Pane {
                radius,
                tint: glass_tint,
                dark: k.dark,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .push_under(
            container(iced::widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(row_fallback),
        )
        .into()
}

/// A sculpted Liquid Glass page heading (`Monitor`, `Vault`, `Settings`):
/// refracts the backdrop inside each letter stroke with specular rim highlights
/// and a soft contact shadow, falling back to a crisp pre-rendered bitmap on CPU.
pub fn title<'a>(k: Colors, label: &'static str) -> Element<'a, Msg> {
    let mask = TitleMask::cached(label);
    let (w, h) = (mask.logical_w, mask.logical_h);
    let cpu = mask.cpu_handles[usize::from(k.dark)].clone();
    Stack::new()
        .push(
            shader_widget(Title { mask, dark: k.dark })
                .width(Length::Fixed(w))
                .height(Length::Fixed(h)),
        )
        .push_under(
            iced::widget::image(cpu)
                .width(Length::Fixed(w))
                .height(Length::Fixed(h)),
        )
        .into()
}

/// A card inside a glass sheet: a soft frosted fill with a bright hairline
/// (glass on glass would show the backdrop, not the sheet it sits on).
pub fn card(k: Colors, radius: f32, tint: Option<Color>) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(
            tint.unwrap_or(if k.dark {
                Color::from_rgba(1., 1., 1., 0.07)
            } else {
                Color::from_rgba(1., 1., 1., 0.60)
            })
            .into(),
        ),
        border: iced::Border {
            color: if k.dark {
                Color::from_rgba(1., 1., 1., 0.14)
            } else {
                Color::from_rgba(1., 1., 1., 0.85)
            },
            width: 1.,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: if k.dark {
                Color::from_rgba(0., 0., 0., 0.18)
            } else {
                Color::from_rgba(0.31, 0.16, 0.08, 0.05)
            },
            offset: Vector::new(0., 2.),
            blur_radius: 8.,
        },
        ..Default::default()
    }
}
