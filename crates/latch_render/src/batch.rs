//! One ordered instance stream for the desktop and offscreen targets.
use crate::scene::{Instance, Scene};
use std::mem::size_of;

#[derive(Debug, Default, Clone, Copy)]
pub struct DrawStats {
    pub instances: usize,
    pub uploaded_bytes: usize,
    pub draws: u32,
    pub gpu_capacity_bytes: usize,
    pub staging_capacity_bytes: usize,
}

pub struct Batch {
    pipeline: wgpu::RenderPipeline,
    buffers: Vec<wgpu::Buffer>,
    visible: Vec<Instance>,
}

/// Fit the same logical 16:9 rectangle inside the physical drawable.
/// Use fractional pixels even for a tiny window so neither axis collapses.
fn viewport(w: u32, h: u32) -> [f32; 4] {
    let scale = (w as f32 / 16.).min(h as f32 / 9.);
    let width = (16. * scale).min(w as f32);
    let height = (9. * scale).min(h as f32);
    [
        (w as f32 - width) * 0.5,
        (h as f32 - height) * 0.5,
        width,
        height,
    ]
}

impl Batch {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("room shapes"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shapes.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("room batch"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0=>Float32x4,1=>Unorm8x4],
                }],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if format.is_srgb() {
                    "srgb_target"
                } else {
                    "plain_target"
                }),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        Self {
            pipeline,
            buffers: Vec::new(),
            visible: Vec::new(),
        }
    }

    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::Texture,
        scene: &Scene,
        alpha: f32,
    ) -> DrawStats {
        scene.visible(alpha, &mut self.visible);
        let bytes = bytemuck::cast_slice(&self.visible);
        // Split only at the device limit, keeping complete instances in painter order.
        let stride = size_of::<Instance>();
        let limit = device.limits().max_buffer_size;
        let per_buffer = (limit / stride as u64).min(u32::MAX as u64) as usize;
        let chunks = bytes.chunks(per_buffer * stride);
        for (index, chunk) in chunks.clone().enumerate() {
            if self.buffers.get(index).map_or(0, |b| b.size()) < chunk.len() as u64 {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("visible shapes"),
                    size: (chunk.len() as u64).next_power_of_two().min(limit),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if index == self.buffers.len() {
                    self.buffers.push(buffer);
                } else {
                    self.buffers[index] = buffer;
                }
            }
            queue.write_buffer(&self.buffers[index], 0, chunk);
        }
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.004,
                            g: 0.006,
                            b: 0.018,
                            a: 1.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if !bytes.is_empty() {
                let [x, y, w, h] = viewport(target.width(), target.height());
                pass.set_viewport(x, y, w, h, 0., 1.);
                pass.set_pipeline(&self.pipeline);
                for (buffer, chunk) in self.buffers.iter().zip(chunks.clone()) {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..4, 0..(chunk.len() / stride) as u32);
                }
            }
        }
        queue.submit([encoder.finish()]);
        DrawStats {
            instances: self.visible.len(),
            uploaded_bytes: bytes.len(),
            draws: chunks.len() as u32,
            gpu_capacity_bytes: self.buffers.iter().map(|b| b.size() as usize).sum(),
            staging_capacity_bytes: self.visible.capacity() * size_of::<Instance>(),
        }
    }
}

#[test]
fn physical_pixels_keep_the_same_view() {
    assert_eq!(viewport(800, 450), [0., 0., 800., 450.]);
    assert_eq!(viewport(1600, 900), [0., 0., 1600., 900.]);
    assert_eq!(viewport(800, 800), [0., 175., 800., 450.]);
    assert_eq!(viewport(1000, 450), [100., 0., 800., 450.]);
    assert!(viewport(1, 1)[3] > 0.);
}
