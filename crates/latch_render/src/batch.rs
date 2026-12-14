//! One depth-tested mesh path for every camera and target.
use crate::{
    camera::{light_matrix, Frustum, MAP_SIZE, SHADOW_WIDTH},
    meshes::Meshes,
    scene::{Instance, Scene},
};
use glam::Vec3;
use std::mem::size_of;
use wgpu::*;

const SAMPLES: u32 = 4;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;

#[derive(Debug, Default, Clone, Copy)]
pub struct DrawStats {
    pub instances: usize,
    pub casters: usize,
    pub draws: u32,
    pub shadow_draws: u32,
    pub uploaded_bytes: usize,
    pub gpu_capacity_bytes: usize,
    pub staging_capacity_bytes: usize,
}
struct Targets {
    size: (u32, u32),
    colour: TextureView,
    depth: TextureView,
}
fn texture(
    d: &Device,
    (width, height): (u32, u32),
    format: TextureFormat,
    sample_count: u32,
) -> TextureView {
    d.create_texture(&TextureDescriptor {
        label: Some("room attachment"),
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
    .create_view(&Default::default())
}

pub struct Batch {
    text: crate::text_batch::TextBatch,
    meshes: Meshes,
    solid: RenderPipeline,
    shadow: RenderPipeline,
    sky: RenderPipeline,
    targets: Option<Targets>,
    map: TextureView,
    uniform: Buffer,
    world: BindGroup,
    lighting: BindGroup,
    srgb: bool,
    bins: [Vec<Instance>; 8],
    buffers: Vec<Buffer>,
}

impl Batch {
    pub fn new(d: &Device, format: TextureFormat) -> Self {
        let shader = d.create_shader_module(ShaderModuleDescriptor {
            label: Some("solids"),
            source: ShaderSource::Wgsl(include_str!("solids.wgsl").into()),
        });
        let uniform = d.create_buffer(&BufferDescriptor {
            label: Some("camera and sun"),
            size: 208,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = |entries: &[BindGroupLayoutEntry]| {
            d.create_bind_group_layout(&BindGroupLayoutDescriptor {
                label: None,
                entries,
            })
        };
        let common = layout(&[BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::VERTEX_FRAGMENT,
            ty: BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }]);
        let light = layout(&[
            BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Texture {
                    sample_type: TextureSampleType::Depth,
                    view_dimension: TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            BindGroupLayoutEntry {
                binding: 1,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Sampler(SamplerBindingType::Comparison),
                count: None,
            },
        ]);
        let map = texture(d, (MAP_SIZE, MAP_SIZE), DEPTH, 1);
        let sampler = d.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            compare: Some(CompareFunction::LessEqual),
            ..Default::default()
        });
        let world = d.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &common,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let lighting = d.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &light,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&map),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&sampler),
                },
            ],
        });
        let layouts = |bind_group_layouts: &[&BindGroupLayout]| {
            d.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts,
                push_constant_ranges: &[],
            })
        };
        let simple = layouts(&[&common]);
        let lit = layouts(&[&common, &light]);
        let buffers = [
            VertexBufferLayout {
                array_stride: 24,
                step_mode: VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3],
            },
            VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![2=>Float32x3,3=>Float32x4,4=>Float32x3,5=>Unorm8x4],
            },
        ];
        let targets = [Some(ColorTargetState {
            format,
            blend: None,
            write_mask: ColorWrites::ALL,
        })];
        let pipeline = |vert: &str, frag: Option<&str>, sky: bool| {
            let shadow = frag.is_none();
            d.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(vert),
                layout: Some(if shadow || sky { &simple } else { &lit }),
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some(vert),
                    buffers: if sky { &[] } else { &buffers },
                    compilation_options: Default::default(),
                },
                fragment: frag.map(|name| FragmentState {
                    module: &shader,
                    entry_point: Some(name),
                    targets: &targets,
                    compilation_options: Default::default(),
                }),
                primitive: PrimitiveState {
                    cull_mode: Some(Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: !sky,
                    depth_compare: CompareFunction::LessEqual,
                    stencil: Default::default(),
                    bias: if shadow {
                        DepthBiasState {
                            constant: 2,
                            slope_scale: 1.5,
                            clamp: 0.,
                        }
                    } else {
                        Default::default()
                    },
                }),
                multisample: MultisampleState {
                    count: if shadow { 1 } else { SAMPLES },
                    ..Default::default()
                },
                multiview: None,
                cache: None,
            })
        };
        Self {
            meshes: Meshes::new(d),
            text: crate::text_batch::TextBatch::new(d, format),
            solid: pipeline("vertex", Some("fragment"), false),
            shadow: pipeline("shadow", None, false),
            sky: pipeline("sky_vertex", Some("sky_fragment"), true),
            targets: None,
            map,
            uniform,
            world,
            lighting,
            srgb: format.is_srgb(),
            bins: Default::default(),
            buffers: vec![],
        }
    }

    pub fn draw(
        &mut self,
        d: &Device,
        q: &Queue,
        target: &Texture,
        scene: &Scene,
        alpha: f32,
    ) -> DrawStats {
        let size = (target.width(), target.height());
        if self.targets.as_ref().map(|t| t.size) != Some(size) {
            self.targets = Some(Targets {
                size,
                colour: texture(d, size, target.format(), SAMPLES),
                depth: texture(d, size, DEPTH, SAMPLES),
            });
        }
        let targets = self.targets.as_ref().unwrap();
        let alpha = alpha.clamp(0., 1.);
        let focus = scene.focus(alpha);
        let [x, y, w, h] = scene.camera.viewport(size.0, size.1);
        let (view, eye) = scene.camera.view(focus, w / h, scene.half);
        let l = scene.lighting;
        let sun = Vec3::from(l.sun_direction)
            .try_normalize()
            .unwrap_or(Vec3::Y);
        let light = light_matrix(focus, sun);
        let rgb = |hex: u32| {
            let [_, r, g, b] = hex.to_be_bytes();
            (Vec3::new(r as f32, g as f32, b as f32) / 255.).powf(2.2)
        };
        let params = [
            view.x_axis,
            view.y_axis,
            view.z_axis,
            view.w_axis,
            light.x_axis,
            light.y_axis,
            light.z_axis,
            light.w_axis,
            eye.extend(size.1 as f32),
            sun.extend(l.sun_strength),
            rgb(l.sky).extend(l.fog_density),
            rgb(l.ground).extend(l.shadows as u8 as f32),
            glam::Vec4::new(
                self.srgb as u8 as f32,
                SHADOW_WIDTH / MAP_SIZE as f32,
                l.ambient_strength,
                0.,
            ),
        ];
        q.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&params.map(|v| v.to_array())),
        );
        scene.extract(
            alpha,
            &Frustum::new(view),
            &Frustum::new(light),
            &mut self.bins,
        );
        let mut stats = DrawStats::default();
        let max = (d.limits().max_buffer_size as usize) / size_of::<Instance>();
        let mut slot = 0;
        for (i, bin) in self.bins.iter().enumerate() {
            stats.staging_capacity_bytes += bin.capacity() * size_of::<Instance>();
            for chunk in bin.chunks(max) {
                let bytes = bytemuck::cast_slice(chunk);
                let len = bytes.len() as u64;
                if self.buffers.get(slot).map_or(0, Buffer::size) < len {
                    let buffer = d.create_buffer(&BufferDescriptor {
                        label: Some("solid instances"),
                        size: len.next_power_of_two().min(d.limits().max_buffer_size),
                        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    if slot == self.buffers.len() {
                        self.buffers.push(buffer)
                    } else {
                        self.buffers[slot] = buffer;
                    }
                }
                q.write_buffer(&self.buffers[slot], 0, bytes);
                slot += 1;
                stats.uploaded_bytes += bytes.len();
                if i < 4 {
                    stats.instances += chunk.len();
                    stats.draws += 1;
                } else {
                    stats.casters += chunk.len();
                    stats.shadow_draws += 1;
                }
            }
        }
        stats.gpu_capacity_bytes = self.buffers.iter().map(|b| b.size() as usize).sum();
        let output = target.create_view(&Default::default());
        let mut encoder = d.create_command_encoder(&Default::default());
        let colours = [Some(RenderPassColorAttachment {
            view: &targets.colour,
            resolve_target: Some(&output),
            ops: Operations {
                load: LoadOp::Clear(Color::BLACK),
                store: StoreOp::Discard,
            },
        })];
        for shadow in [true, false] {
            if shadow && !l.shadows {
                continue;
            }
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: if shadow { &[] } else { &colours },
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: if shadow { &self.map } else { &targets.depth },
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.),
                        store: if shadow {
                            StoreOp::Store
                        } else {
                            StoreOp::Discard
                        },
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.world, &[]);
            if shadow {
                pass.set_pipeline(&self.shadow);
            } else {
                pass.set_viewport(x, y, w, h, 0., 1.);
                pass.set_pipeline(&self.sky);
                pass.draw(0..3, 0..1);
                stats.draws += 1;
                pass.set_pipeline(&self.solid);
                pass.set_bind_group(1, &self.lighting, &[]);
            }
            pass.set_vertex_buffer(0, self.meshes.vertices.slice(..));
            pass.set_index_buffer(self.meshes.indices.slice(..), IndexFormat::Uint32);
            let mut slot = if shadow { stats.draws as usize } else { 0 };
            for (kind, range) in self.meshes.ranges.iter().enumerate() {
                for chunk in self.bins[kind + if shadow { 4 } else { 0 }].chunks(max) {
                    pass.set_vertex_buffer(1, self.buffers[slot].slice(..));
                    pass.draw_indexed(range.clone(), 0, 0..chunk.len() as u32);
                    slot += 1;
                }
            }
        }
        if self
            .text
            .draw(d, q, &mut encoder, &output, [size.0, size.1], &scene.hud)
        {
            stats.draws += 1;
        }
        q.submit([encoder.finish()]);
        stats
    }
}
