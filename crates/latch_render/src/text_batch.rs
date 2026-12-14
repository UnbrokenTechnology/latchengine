use crate::text::{self, Hud};
use wgpu::*;

struct Atlas {
    masks: Texture,
    group: BindGroup,
    quads: Buffer,
    versions: Vec<(u64, u32, u32)>,
    panel_height: u32,
    size: [u32; 2],
}
pub(crate) struct TextBatch {
    pipeline: RenderPipeline,
    atlas: Option<Atlas>,
    pixels: Vec<u8>,
    font: ab_glyph::FontRef<'static>,
}
const MARGIN_DIVISOR: u32 = 26;
const SMALL_WINDOW_DIVISOR: u32 = 6;
const LABEL_HEIGHT_DIVISOR: u32 = 11;
const MIN_MARGIN: u32 = 8;
const MIN_HEIGHT: u32 = 30;
const MAX_HEIGHT: u32 = 160;
const ANCHORS: usize = 6;

fn layout([width, height]: [u32; 2], rows: u32) -> (u32, u32, u32) {
    let margin = (height / MARGIN_DIVISOR)
        .max(MIN_MARGIN)
        .min(width.min(height) / SMALL_WINDOW_DIVISOR);
    let available = (height - 2 * margin) / rows;
    (
        width - 2 * margin,
        (height / LABEL_HEIGHT_DIVISOR)
            .clamp(MIN_HEIGHT, MAX_HEIGHT)
            .min(available.max(1)),
        margin,
    )
}
impl TextBatch {
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("HUD"),
            source: ShaderSource::Wgsl(include_str!("text.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("screen labels"),
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[VertexBufferLayout {
                    array_stride: 24,
                    step_mode: VertexStepMode::Instance,
                    attributes: &vertex_attr_array![0=>Float32x4,1=>Float32x2],
                }],
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        Self {
            pipeline,
            atlas: None,
            pixels: vec![],
            font: text::font(),
        }
    }
    pub fn draw(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        output: &TextureView,
        size: [u32; 2],
        hud: &Hud,
    ) -> bool {
        let count = hud
            .visible()
            .count()
            .min(device.limits().max_texture_array_layers as usize);
        if count == 0 {
            return false;
        }
        let mut totals = [0u32; ANCHORS];
        for label in hud.visible().take(count) {
            totals[label.anchor as usize] += 1;
        }
        let mut stacked = [0u32; ANCHORS];
        let (max_width, panel_height, margin) = layout(size, *totals.iter().max().unwrap());
        if self.atlas.as_ref().is_none_or(|atlas| {
            atlas.size != size || atlas.panel_height != panel_height || atlas.versions.len() < count
        }) {
            let capacity = count
                .max(2)
                .next_power_of_two()
                .min(device.limits().max_texture_array_layers as usize);
            let masks = device.create_texture(&TextureDescriptor {
                label: Some("text masks"),
                dimension: TextureDimension::D2,
                format: TextureFormat::R8Unorm,
                size: Extent3d {
                    width: max_width,
                    height: panel_height,
                    depth_or_array_layers: capacity as u32,
                },
                mip_level_count: 1,
                sample_count: 1,
                usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = masks.create_view(&TextureViewDescriptor {
                dimension: Some(TextureViewDimension::D2Array),
                ..Default::default()
            });
            let group = device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&view),
                }],
            });
            let quads = device.create_buffer(&BufferDescriptor {
                label: None,
                size: 24 * capacity as u64,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.atlas = Some(Atlas {
                masks,
                group,
                quads,
                versions: vec![(0, 0, 0); capacity],
                panel_height,
                size,
            });
        }
        let atlas = self.atlas.as_mut().unwrap();
        for (layer, label) in hud.visible().take(count).enumerate() {
            let anchor = label.anchor as usize;
            let row = stacked[anchor];
            stacked[anchor] += 1;
            let rows = totals[anchor];
            let version = (label.revision, row, rows);
            if atlas.versions[layer] == version {
                continue;
            }
            let width = text::raster(
                &self.font,
                label.text(),
                max_width,
                panel_height,
                &mut self.pixels,
            );
            queue.write_texture(
                ImageCopyTexture {
                    texture: &atlas.masks,
                    mip_level: 0,
                    origin: Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    aspect: TextureAspect::All,
                },
                &self.pixels,
                ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(max_width),
                    rows_per_image: None,
                },
                Extent3d {
                    width,
                    height: panel_height,
                    depth_or_array_layers: 1,
                },
            );
            let [x, y, dx, dy] =
                text::rect(label.anchor, [width, panel_height], size, margin, row, rows);
            queue.write_buffer(
                &atlas.quads,
                layer as u64 * 24,
                bytemuck::cast_slice(&[x, y, dx, dy, width as f32, panel_height as f32]),
            );
            atlas.versions[layer] = version;
        }
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("HUD"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: output,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &atlas.group, &[]);
        pass.set_vertex_buffer(0, atlas.quads.slice(..));
        pass.draw(0..4, 0..count as u32);
        true
    }
}

#[test]
fn resized_labels_stay_in_bounds() {
    use text::Anchor::*;
    for size in [
        [1, 1],
        [20, 400],
        [800, 450],
        [1600, 900],
        [270, 1200],
        [4096, 2160],
    ] {
        let (max_width, panel_height, margin) = layout(size, 1);
        for anchor in [
            TopLeft,
            TopRight,
            BottomLeft,
            BottomRight,
            Centre,
            BottomCentre,
        ] {
            let [x, y, dx, dy] = text::rect(anchor, [max_width, panel_height], size, margin, 0, 1);
            assert!(x >= -1. && x + dx <= 1.001 && y <= 1. && y + dy >= -1.001);
        }
    }
}

#[test]
fn four_scores_stack_inside_the_safe_area() {
    use text::Anchor::*;
    for size in [[320, 150], [800, 450], [1600, 900]] {
        let (width, height, margin) = layout(size, 4);
        for anchor in [
            TopLeft,
            TopRight,
            Centre,
            BottomLeft,
            BottomRight,
            BottomCentre,
        ] {
            let mut previous: Option<f32> = None;
            for row in 0..4 {
                let [_, top, _, delta] = text::rect(anchor, [width, height], size, margin, row, 4);
                assert!(top <= 1. && top + delta >= -1.001);
                if let Some(last) = previous {
                    assert!((top - last).abs() + 0.0001 >= delta.abs());
                }
                previous = Some(top);
            }
        }
    }
}
