use crate::text::{self, Hud};
use wgpu::*;

struct Atlas {
    masks: Texture,
    group: BindGroup,
    quads: Buffer,
    versions: Vec<u64>,
    size: [u32; 2],
}
pub(crate) struct TextBatch {
    pipeline: RenderPipeline,
    atlas: Option<Atlas>,
    pixels: Vec<u8>,
    font: ab_glyph::FontRef<'static>,
}
fn layout([w, h]: [u32; 2]) -> (u32, u32, u32) {
    let margin = (h / 26).max(8).min(w / 6).min(h / 6);
    (
        w - 2 * margin,
        (h / 11).clamp(30, 160).min(h - 2 * margin),
        margin,
    )
}
impl TextBatch {
    pub fn new(d: &Device, format: TextureFormat) -> Self {
        let shader = d.create_shader_module(ShaderModuleDescriptor {
            label: Some("HUD"),
            source: ShaderSource::Wgsl(include_str!("text.wgsl").into()),
        });
        let pipeline = d.create_render_pipeline(&RenderPipelineDescriptor {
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
        d: &Device,
        q: &Queue,
        encoder: &mut CommandEncoder,
        output: &TextureView,
        size: [u32; 2],
        hud: &Hud,
    ) -> bool {
        let count = hud
            .visible()
            .count()
            .min(d.limits().max_texture_array_layers as usize);
        if count == 0 {
            return false;
        }
        let (w, h, margin) = layout(size);
        if self
            .atlas
            .as_ref()
            .is_none_or(|a| a.size != size || a.versions.len() < count)
        {
            let capacity = count
                .max(2)
                .next_power_of_two()
                .min(d.limits().max_texture_array_layers as usize);
            let masks = d.create_texture(&TextureDescriptor {
                label: Some("text masks"),
                dimension: TextureDimension::D2,
                format: TextureFormat::R8Unorm,
                size: Extent3d {
                    width: w,
                    height: h,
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
            let group = d.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&view),
                }],
            });
            let quads = d.create_buffer(&BufferDescriptor {
                label: None,
                size: 24 * capacity as u64,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.atlas = Some(Atlas {
                masks,
                group,
                quads,
                versions: vec![0; capacity],
                size,
            });
        }
        let a = self.atlas.as_mut().unwrap();
        for (i, label) in hud.visible().take(count).enumerate() {
            if a.versions[i] == label.revision {
                continue;
            }
            let width = text::raster(&self.font, label.text(), w, h, &mut self.pixels);
            q.write_texture(
                ImageCopyTexture {
                    texture: &a.masks,
                    mip_level: 0,
                    origin: Origin3d {
                        x: 0,
                        y: 0,
                        z: i as u32,
                    },
                    aspect: TextureAspect::All,
                },
                &self.pixels,
                ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(w),
                    rows_per_image: None,
                },
                Extent3d {
                    width,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            let [x, y, dx, dy] = text::rect(label.anchor, [width, h], size, margin);
            q.write_buffer(
                &a.quads,
                i as u64 * 24,
                bytemuck::cast_slice(&[x, y, dx, dy, width as f32, h as f32]),
            );
            a.versions[i] = label.revision;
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
        pass.set_bind_group(0, &a.group, &[]);
        pass.set_vertex_buffer(0, a.quads.slice(..));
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
        let (w, h, m) = layout(size);
        for anchor in [
            TopLeft,
            TopRight,
            BottomLeft,
            BottomRight,
            Centre,
            BottomCentre,
        ] {
            let [x, y, dx, dy] = text::rect(anchor, [w, h], size, m);
            assert!(x >= -1. && x + dx <= 1.001 && y <= 1. && y + dy >= -1.001);
        }
    }
}
