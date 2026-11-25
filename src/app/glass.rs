//! The window's background and BeauCold's card styles.
//!
//! The background is drawn by a small GPU shader so the window, which has
//! no title bar and is see-through, gets rounded corners like on macOS. On
//! the CPU renderer the shader doesn't run and the corners stay square.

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

    /// The built-in background: BeauCold's flat warm page colour.
    pub fn built_in(dark: bool) -> Self {
        let c: [u8; 4] = if dark {
            [0x26, 0x26, 0x24, 255]
        } else {
            [0xf7, 0xf5, 0xee, 255]
        };
        Self::new(4, 4, c.repeat(16))
    }
}

/// The window's corner radius, logical pixels (like macOS).
const WINDOW_RADIUS: f32 = 12.;

/// Draws the backdrop, filling the area it's given (cover-fit to the window).
pub struct BackdropView(pub Arc<Backdrop>);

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

#[derive(Debug, Clone)]
enum Kind {
    Backdrop,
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
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    dummy_mask: wgpu::TextureView,
    /// The backdrop on the GPU: its id, texture view (all levels), levels.
    texture: Option<(u64, wgpu::Texture, wgpu::TextureView, u32, u32, u32)>,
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
        let make = |entry: &str, blend: Option<wgpu::BlendState>| {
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
                        blend,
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
            // The backdrop replaces what is under it, so its corners are see-through.
            backdrop: make("fs_backdrop", None),
            layout,
            sampler,
            dummy_mask,
            texture: None,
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
        let Some((tw, th)) = pipeline.texture.as_ref().map(|t| (t.4, t.5)) else {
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
                params: [WINDOW_RADIUS * scale, 0., 0., 0.],
                cover,
                ..Default::default()
            },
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
use iced::widget::{container, shader as shader_widget};
use iced::{Element, Length, Theme};

/// The card look: white on the warm page (graphite in dark mode), a thin
/// warm border, no shadow.
fn card_style(k: Colors, radius: f32, tint: Option<Color>) -> container::Style {
    container::Style {
        background: Some(
            tint.unwrap_or(if k.dark {
                Color::from_rgb8(48, 48, 46)
            } else {
                Color::WHITE
            })
            .into(),
        ),
        border: iced::Border {
            color: if k.dark {
                Color::from_rgb8(58, 57, 54)
            } else {
                Color::from_rgb8(232, 227, 215)
            },
            width: 1.,
            radius: radius.into(),
        },
        ..Default::default()
    }
}

/// `content` on a card with corners of `radius`. `tint` colours it (an
/// alert, a selection); `None` is the plain card.
pub fn panel<'a>(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    container(content)
        .style(move |_: &Theme| card_style(k, radius, tint))
        .into()
}

/// The same card, for rows and tiles.
pub fn tile<'a>(
    k: Colors,
    radius: f32,
    tint: Option<Color>,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    panel(k, radius, tint, content)
}

/// The card look as a container style, for groups inside a card: a touch
/// warmer than the card so they read as a group.
pub fn card(k: Colors, radius: f32, tint: Option<Color>) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let mut style = card_style(k, radius, tint);
        if tint.is_none() {
            style.background = Some(
                if k.dark {
                    Color::from_rgb8(42, 42, 40)
                } else {
                    Color::from_rgb8(251, 250, 246)
                }
                .into(),
            );
        }
        style
    }
}

/// The whole-window background, drawn by the GPU so the window's corners
/// are rounded.
pub fn backdrop<'a>(picture: &Arc<Backdrop>) -> Element<'a, Msg> {
    shader_widget(BackdropView(Arc::clone(picture)))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// A page heading (`Monitor`, `Vault`, `Settings`): a large serif.
pub fn title<'a>(k: Colors, label: &'static str) -> Element<'a, Msg> {
    iced::widget::text(label)
        .size(40)
        .color(k.text)
        .font(crate::theme::serif_font())
        .into()
}
