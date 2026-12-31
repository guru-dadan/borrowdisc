//! The PS1 picture drawn again with a graphics card, several times finer.
//!
//! The emulator draws everything itself and lists what it drew
//! ([`borrowdisc_core::gpu::Command`]). [`Renderer`] draws that list into a
//! copy of the video memory that is `scale` times as large. The game never
//! sees this copy, so nothing here changes how it runs.
//!
//! Where it differs from the emulator's own drawing: mixed colours are rounded
//! a little differently, and a see-through shape ignores the mask test.
//!
//! The crate knows nothing of windows, so any program with a `wgpu` device can
//! use it.

use borrowdisc_core::gpu::{Area, Command, Corner, Style, VRAM_HEIGHT, VRAM_WIDTH};
use wgpu::util::DeviceExt;

#[cfg(test)]
mod tests;

/// The largest number of times finer than the console.
pub const MOST_SCALE: u32 = 8;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const TEXTURED: u32 = 1;
const RAW: u32 = 8;
const DITHER: u32 = 16;
const SET_MASK: u32 = 32;
const SOLID_TEXELS: u32 = 64;
const SEE_THROUGH_TEXELS: u32 = 128;
const FROM_NATIVE: u32 = 256;

/// The pipelines, in the order they are made.
const SOLID: usize = 0;
const SOLID_WHERE_NOT_MASKED: usize = 1;
/// The four ways of mixing follow, in the order the console numbers them.
const MIXED: usize = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct Vertex {
    position: [f32; 2],
    color: [f32; 3],
    uv: [f32; 2],
    page_clut: [u32; 4],
    window: u32,
    flags: u32,
    clip: [u32; 4],
}

/// Vertices drawn with one pipeline.
struct Batch {
    pipeline: usize,
    start: u32,
    end: u32,
}

#[derive(Default)]
struct Shapes {
    vertices: Vec<Vertex>,
    batches: Vec<Batch>,
}

impl Shapes {
    fn add(&mut self, pipeline: usize, flags: u32, vertices: &[Vertex]) {
        let start = self.vertices.len() as u32;
        self.vertices.extend(vertices.iter().map(|&vertex| Vertex {
            flags: vertex.flags | flags,
            ..vertex
        }));
        let end = self.vertices.len() as u32;
        match self.batches.last_mut() {
            Some(last) if last.pipeline == pipeline => last.end = end,
            _ => self.batches.push(Batch {
                pipeline,
                start,
                end,
            }),
        }
    }

    /// Adds the triangles of one shape the way its style asks.
    fn styled(&mut self, style: Style, vertices: &[Vertex]) {
        let solid = if style.check_mask {
            SOLID_WHERE_NOT_MASKED
        } else {
            SOLID
        };
        match style.blend {
            None => self.add(solid, 0, vertices),
            Some(mode) => {
                let mixed = MIXED + usize::from(mode & 3);
                if style.texture.is_some() {
                    // Only some texels of a see-through texture are mixed.
                    self.add(solid, SOLID_TEXELS, vertices);
                    self.add(mixed, SEE_THROUGH_TEXELS, vertices);
                } else {
                    self.add(mixed, 0, vertices);
                }
            }
        }
    }
}

struct Picture {
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scale: u32,
    /// The finer video memory.
    large: wgpu::Texture,
    large_view: wgpu::TextureView,
    /// Room to copy through, made when first needed.
    spare: Option<wgpu::Texture>,
    /// The video memory at its real size, for textures.
    native: wgpu::Texture,
    shapes: [wgpu::RenderPipeline; 6],
    shapes_bind: wgpu::BindGroup,
    present: wgpu::RenderPipeline,
    present_bind: wgpu::BindGroup,
    origin: wgpu::Buffer,
    picture: Option<Picture>,
}

impl Renderer {
    /// `scale` times finer than the console, as far as the device allows.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, scale: u32) -> Self {
        let device = device.clone();
        let fits = device.limits().max_texture_dimension_2d / VRAM_WIDTH as u32;
        let scale = scale.min(fits).clamp(1, MOST_SCALE);
        let large = texture(
            &device,
            (VRAM_WIDTH as u32 * scale, VRAM_HEIGHT as u32 * scale),
            FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
        );
        let large_view = large.create_view(&Default::default());
        let native = texture(
            &device,
            (VRAM_WIDTH as u32, VRAM_HEIGHT as u32),
            wgpu::TextureFormat::R16Uint,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );

        let shader = device.create_shader_module(wgpu::include_wgsl!("shapes.wgsl"));
        let layout = bind_layout(&device, wgpu::TextureSampleType::Uint);
        let shapes = std::array::from_fn(|index| shape_pipeline(&device, &shader, &layout, index));
        let size = uniform(&device, &[scale, 0, 0, 0]);
        let shapes_bind = bind(&device, &layout, &size, &native);

        let shader = device.create_shader_module(wgpu::include_wgsl!("present.wgsl"));
        let layout = bind_layout(
            &device,
            wgpu::TextureSampleType::Float { filterable: false },
        );
        let present = pipeline(&device, &shader, &layout, &[], None);
        let origin = uniform(&device, &[0, 0, 0, 0]);
        let present_bind = bind(&device, &layout, &origin, &large);

        Self {
            device,
            queue: queue.clone(),
            scale,
            large,
            large_view,
            spare: None,
            native,
            shapes,
            shapes_bind,
            present,
            present_bind,
            origin,
            picture: None,
        }
    }

    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// Draws what the emulator listed, in its order.
    pub fn draw(&mut self, commands: &[Command]) {
        if commands.is_empty() {
            return;
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut shapes = Shapes::default();
        for command in commands {
            match command {
                Command::Triangle {
                    corners,
                    style,
                    clip,
                } => shapes.styled(*style, &self.triangle(*corners, *style, *clip)),
                Command::Rectangle {
                    corner,
                    width,
                    height,
                    style,
                } => shapes.styled(*style, &self.rectangle(*corner, *width, *height, *style)),
                Command::Write { area, pixels } => {
                    self.flush(&mut encoder, &mut shapes);
                    self.upload(&mut encoder, *area, pixels);
                    let corner = Corner {
                        x: area.x as i32,
                        y: area.y as i32,
                        ..Corner::default()
                    };
                    let (width, height) = (area.width as i32, area.height as i32);
                    let quad = self.rectangle(corner, width, height, Style::default());
                    shapes.add(SOLID, FROM_NATIVE, &quad);
                    // The next write may replace what this one reads.
                    self.flush(&mut encoder, &mut shapes);
                }
                Command::Sync { area, pixels } => {
                    self.flush(&mut encoder, &mut shapes);
                    self.upload(&mut encoder, *area, pixels);
                }
                Command::Copy { from, to } => {
                    self.flush(&mut encoder, &mut shapes);
                    self.copy(&mut encoder, *from, *to);
                }
            }
        }
        self.flush(&mut encoder, &mut shapes);
        self.queue.submit([encoder.finish()]);
    }

    /// The part `area` of the finer video memory as a picture, and its size.
    /// The view stays the same one as long as the size does.
    pub fn present(&mut self, area: Area) -> (&wgpu::TextureView, u32, u32, bool) {
        let width = area.width as u32 * self.scale;
        let height = area.height as u32 * self.scale;
        let new = self
            .picture
            .as_ref()
            .is_none_or(|picture| (picture.width, picture.height) != (width, height));
        if new {
            let made = texture(
                &self.device,
                (width, height),
                FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            );
            self.picture = Some(Picture {
                view: made.create_view(&Default::default()),
                width,
                height,
            });
        }
        let at = [area.x as u32 * self.scale, area.y as u32 * self.scale, 0, 0];
        self.queue
            .write_buffer(&self.origin, 0, &bytes_of_words(&at));
        let picture = self.picture.as_ref().expect("made above");
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = begin(&mut encoder, &picture.view);
            pass.set_pipeline(&self.present);
            pass.set_bind_group(0, &self.present_bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        (&picture.view, width, height, new)
    }

    fn vertex(&self, position: [f32; 2], corner: Corner, style: Style, clip: [u32; 4]) -> Vertex {
        let mut vertex = Vertex {
            position,
            color: corner.color.map(f32::from),
            uv: [corner.u as f32, corner.v as f32],
            page_clut: [0; 4],
            window: 0,
            flags: 0,
            clip,
        };
        if let Some(texture) = style.texture {
            let (page, clut) = (texture.page, texture.clut);
            vertex.page_clut = [page.0, page.1, clut.0, clut.1].map(u32::from);
            vertex.window = texture.window;
            let depth = match texture.depth {
                4 => 0,
                8 => 1,
                _ => 2,
            };
            vertex.flags = TEXTURED | depth << 1 | if texture.raw { RAW } else { 0 };
        }
        if style.dither {
            vertex.flags |= DITHER;
        }
        if style.set_mask {
            vertex.flags |= SET_MASK;
        }
        vertex
    }

    fn triangle(&self, corners: [Corner; 3], style: Style, clip: [i32; 4]) -> [Vertex; 3] {
        let scale = self.scale as f32;
        let [left, top, right, bottom] = clip.map(|edge| edge.max(0) as u32);
        let clip = [left, top, right + 1, bottom + 1].map(|edge| edge * self.scale);
        corners.map(|corner| {
            // The emulator tests a pixel at its own position, the card at its
            // middle: half a pixel of the finer copy puts them together.
            let position = [corner.x, corner.y].map(|value| value as f32 * scale + 0.5);
            self.vertex(position, corner, style, clip)
        })
    }

    fn rectangle(&self, corner: Corner, width: i32, height: i32, style: Style) -> [Vertex; 6] {
        let whole = [
            0,
            0,
            VRAM_WIDTH as u32 * self.scale,
            VRAM_HEIGHT as u32 * self.scale,
        ];
        [(0, 0), (1, 0), (0, 1), (0, 1), (1, 0), (1, 1)].map(|(right, down)| {
            let (across, below) = (width * right, height * down);
            let position = [corner.x + across, corner.y + below]
                .map(|value| (value * self.scale as i32) as f32);
            let there = Corner {
                u: corner.u + across,
                v: corner.v + below,
                ..corner
            };
            self.vertex(position, there, style, whole)
        })
    }

    /// Draws the shapes collected so far.
    fn flush(&self, encoder: &mut wgpu::CommandEncoder, shapes: &mut Shapes) {
        if shapes.batches.is_empty() {
            return;
        }
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: &bytes_of_vertices(&shapes.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let mut pass = begin(encoder, &self.large_view);
        pass.set_bind_group(0, &self.shapes_bind, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for batch in &shapes.batches {
            pass.set_pipeline(&self.shapes[batch.pipeline]);
            // Half of each, or a quarter of the new colour.
            let part = if batch.pipeline == MIXED + 3 {
                0.25
            } else {
                0.5
            };
            pass.set_blend_constant(wgpu::Color {
                r: part,
                g: part,
                b: part,
                a: part,
            });
            pass.draw(batch.start..batch.end, 0..1);
        }
        drop(pass);
        shapes.vertices.clear();
        shapes.batches.clear();
    }

    /// Puts pixels into the video memory at its real size.
    fn upload(&self, encoder: &mut wgpu::CommandEncoder, area: Area, pixels: &[u16]) {
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let row = (area.width * 2).next_multiple_of(align);
        let mut bytes = vec![0; row * area.height];
        for (line, pixels) in bytes.chunks_mut(row).zip(pixels.chunks(area.width)) {
            for (two, pixel) in line.chunks_mut(2).zip(pixels) {
                two.copy_from_slice(&pixel.to_le_bytes());
            }
        }
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: &bytes,
                usage: wgpu::BufferUsages::COPY_SRC,
            });
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row as u32),
                    rows_per_image: None,
                },
            },
            at(&self.native, area.x as u32, area.y as u32),
            extent(area.width as u32, area.height as u32),
        );
    }

    fn copy(&mut self, encoder: &mut wgpu::CommandEncoder, from: Area, to: (usize, usize)) {
        let scale = self.scale;
        let spare = self.spare.get_or_insert_with(|| {
            texture(
                &self.device,
                (self.large.width(), self.large.height()),
                FORMAT,
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            )
        });
        let size = extent(from.width as u32 * scale, from.height as u32 * scale);
        let source = at(&self.large, from.x as u32 * scale, from.y as u32 * scale);
        encoder.copy_texture_to_texture(source, at(spare, 0, 0), size);
        let destination = at(&self.large, to.0 as u32 * scale, to.1 as u32 * scale);
        encoder.copy_texture_to_texture(at(spare, 0, 0), destination, size);
    }
}

fn at(texture: &wgpu::Texture, x: u32, y: u32) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: wgpu::Origin3d { x, y, z: 0 },
        aspect: wgpu::TextureAspect::All,
    }
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn texture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: extent(width, height),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn bytes_of_words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The vertices as the pipelines read them: field by field, as declared.
fn bytes_of_vertices(vertices: &[Vertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(std::mem::size_of_val(vertices));
    for vertex in vertices {
        let numbers = [&vertex.position[..], &vertex.color, &vertex.uv].concat();
        bytes.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
        let words = [
            &vertex.page_clut[..],
            &[vertex.window, vertex.flags],
            &vertex.clip,
        ]
        .concat();
        bytes.extend(bytes_of_words(&words));
    }
    bytes
}

fn uniform(device: &wgpu::Device, words: &[u32; 4]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &bytes_of_words(words),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

/// A uniform and a texture that is read pixel by pixel.
fn bind_layout(device: &wgpu::Device, sample: wgpu::TextureSampleType) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty,
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            entry(
                0,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                1,
                wgpu::BindingType::Texture {
                    sample_type: sample,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
        ],
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    let view = texture.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
        ],
    })
}

fn shape_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    index: usize,
) -> wgpu::RenderPipeline {
    use wgpu::{BlendFactor as Factor, BlendOperation as Operation};

    // The mask bit of the new pixel replaces the old one.
    let replace = wgpu::BlendComponent::REPLACE;
    let part = |src_factor, dst_factor, operation| wgpu::BlendComponent {
        src_factor,
        dst_factor,
        operation,
    };
    let blend = match index {
        SOLID => None,
        SOLID_WHERE_NOT_MASKED => {
            // A masked pixel has an alpha of one and so stays.
            let kept = part(Factor::OneMinusDstAlpha, Factor::DstAlpha, Operation::Add);
            Some(wgpu::BlendState {
                color: kept,
                alpha: kept,
            })
        }
        _ => {
            let color = match index - MIXED {
                0 => part(Factor::Constant, Factor::Constant, Operation::Add),
                1 => part(Factor::One, Factor::One, Operation::Add),
                2 => part(Factor::One, Factor::One, Operation::ReverseSubtract),
                _ => part(Factor::Constant, Factor::One, Operation::Add),
            };
            Some(wgpu::BlendState {
                color,
                alpha: replace,
            })
        }
    };
    let attributes = wgpu::vertex_attr_array![
        0 => Float32x2,
        1 => Float32x3,
        2 => Float32x2,
        3 => Uint32x4,
        4 => Uint32,
        5 => Uint32,
        6 => Uint32x4,
    ];
    let buffer = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attributes,
    };
    pipeline(device, shader, layout, &[Some(buffer)], blend)
}

fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A pass that draws over what `view` already holds.
fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}
