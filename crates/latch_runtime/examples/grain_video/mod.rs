//! The sand model of the grain videos and an offscreen renderer for it,
//! shared by poc5_grain_video and poc6_locked_sleep.
#![allow(dead_code)]

use glam::{Mat4, Vec3};
use latch_core::collision::{BoxWalls, GrainComponents, GrainMotion, SleepParams, SphereParams};
use latch_core::define_component;
use std::process::Command;
use std::time::Instant;
use wgpu::util::DeviceExt;

pub const D: i32 = 2_000; // grain diameter in engine units (1 cm)
pub const GRAVITY: i16 = -50; // units per tick², straight down
pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;
pub const FPS: u32 = 60;
/// Snapshot positions are stored as engine units / 8 in i16.
pub const SNAPSHOT_SHIFT: i32 = 3;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}
define_component!(Pos, 5_001, "Poc5Pos");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Vel {
    pub x: i16,
    pub y: i16,
    pub z: i16,
    /// The resolver's rest counter (see `SleepParams`).
    pub rest: u16,
}
define_component!(Vel, 5_002, "Poc5Vel");

impl Vel {
    pub const ZERO: Self = Self { x: 0, y: 0, z: 0, rest: 0 };
}

pub struct Sand;

impl GrainComponents for Sand {
    type Position = Pos;
    type Velocity = Vel;

    fn load(p: Pos, v: Vel) -> GrainMotion {
        GrainMotion { pos: [p.x, p.y, p.z], vel: [v.x, v.y, v.z], rest: v.rest, frac: [0; 3], record: Default::default() }
    }

    fn store(m: GrainMotion) -> (Pos, Vel) {
        let [x, y, z] = m.pos;
        (Pos { x, y, z }, Vel { x: m.vel[0], y: m.vel[1], z: m.vel[2], rest: m.rest })
    }
}

/// The sand model in a box of `±half_width` (x and z) with its floor at y = 0.
pub fn sand_params(half_width: i32) -> SphereParams {
    let r = D / 2;
    SphereParams {
        diameter: D,
        walls: BoxWalls { min: [-half_width + r, r, -half_width + r], max: [half_width - r, i32::MAX, half_width - r] },
        gravity: [0, GRAVITY, 0],
        contact_margin: D / 4,
        linear_damping: latch_core::Fraction::new(0.9),
        tangent_friction: latch_core::Fraction::new(0.2),
        sleep: SleepParams::for_diameter(D),
    }
}

/// A fixed pseudo-random sequence (LCG), `next(bound)` in `0..bound`.
pub fn lcg(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |bound| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (state >> 33) % bound
    }
}

pub fn shuffled(count: usize, seed: u64) -> Vec<usize> {
    let mut next = lcg(seed);
    let mut order: Vec<usize> = (0..count).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, next(i as u64 + 1) as usize);
    }
    order
}

/// Where the camera looks from, in diameters; it orbits around y.
#[derive(Clone, Copy)]
pub struct Camera {
    pub target: [f32; 3],
    pub distance: f32,
    pub height: f32,
    pub yaw: f32,
    /// Radians per second of video.
    pub orbit: f32,
}

/// The 1-minute load average (macOS `sysctl vm.loadavg`), or "?".
pub fn load_average() -> String {
    Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.split_whitespace().nth(1).map(str::to_string))
        .unwrap_or_else(|| "?".into())
}

/// The edges of a box from `lo` to `hi`, in diameters.
pub fn box_lines(half_width: i32, lo: i32, hi: i32) -> Vec<[f32; 3]> {
    let (w, lo, hi) = (half_width as f32 / D as f32, lo as f32 / D as f32, hi as f32 / D as f32);
    let corners = [[-w, -w], [w, -w], [w, w], [-w, w]];
    let mut lines = Vec::new();
    for k in 0..4 {
        let (a, b) = (corners[k], corners[(k + 1) % 4]);
        lines.extend([[a[0], lo, a[1]], [b[0], lo, b[1]], [a[0], hi, a[1]], [b[0], hi, b[1]], [a[0], lo, a[1]], [a[0], hi, a[1]]]);
    }
    lines
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Uniforms {
    view: [[f32; 4]; 4],
    proj: [[f32; 4]; 4],
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    grain_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    msaa_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    instances: wgpu::Buffer,
}

pub const SAMPLES: u32 = 4;
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl Renderer {
    pub fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::all(), ..Default::default() });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .expect("no GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("poc5"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits { max_buffer_size: 1 << 30, ..wgpu::Limits::default() },
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))
        .expect("no GPU device");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grain_sphere"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/grain_sphere.wgsl").into()),
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let pipeline = |vs: &str, fs: &str, buffer: wgpu::VertexBufferLayout, topology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), buffers: &[buffer], compilation_options: Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                multiview: None,
                cache: None,
            })
        };
        let grain_pipeline = pipeline(
            "vs_grain",
            "fs_grain",
            wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Instance, attributes: &wgpu::vertex_attr_array![0 => Sint16x4] },
            wgpu::PrimitiveTopology::TriangleList,
        );
        let line_pipeline = pipeline(
            "vs_line",
            "fs_line",
            wgpu::VertexBufferLayout { array_stride: 12, step_mode: wgpu::VertexStepMode::Vertex, attributes: &wgpu::vertex_attr_array![0 => Float32x3] },
            wgpu::PrimitiveTopology::LineList,
        );
        let size = wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 };
        let texture = |format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor { label: None, size, mip_level_count: 1, sample_count: samples, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] })
        };
        let msaa = texture(COLOR_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let depth = texture(DEPTH_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let target = texture(COLOR_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(WIDTH * HEIGHT * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 8, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Self {
            msaa_view: msaa.create_view(&Default::default()),
            depth_view: depth.create_view(&Default::default()),
            target_view: target.create_view(&Default::default()),
            target,
            readback,
            instances,
            device,
            queue,
            grain_pipeline,
            line_pipeline,
            uniform_buffer,
            bind_group,
        }
    }

    /// The box edges (pairs of points, in diameters) as a vertex buffer.
    pub fn line_buffer(&self, lines: &[[f32; 3]]) -> wgpu::Buffer {
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lines"),
            contents: bytemuck::cast_slice(lines),
            usage: wgpu::BufferUsages::VERTEX,
        })
    }

    /// Draw `grains` and the box edges seen from `camera` at `seconds`;
    /// returns the draw time in ms (upload, GPU work, waiting for it).
    pub fn draw(&mut self, grains: &[[i16; 4]], lines: &wgpu::Buffer, line_count: u32, camera: &Camera, seconds: f32) -> f64 {
        let started = Instant::now();
        let yaw = camera.yaw + camera.orbit * seconds;
        let target = Vec3::from(camera.target);
        let eye = target + Vec3::new(camera.distance * yaw.cos(), camera.height, camera.distance * yaw.sin());
        let uniforms = Uniforms {
            view: Mat4::look_at_rh(eye, target, Vec3::Y).to_cols_array_2d(),
            proj: Mat4::perspective_rh(40f32.to_radians(), WIDTH as f32 / HEIGHT as f32, 0.5, 5_000.0).to_cols_array_2d(),
        };
        self.queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
        let bytes: &[u8] = bytemuck::cast_slice(grains);
        if (bytes.len() as u64) > self.instances.size() {
            self.instances = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.instances, 0, bytes);
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.msaa_view,
                    resolve_target: Some(&self.target_view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.012, g: 0.014, b: 0.02, a: 1.0 }), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_pipeline(&self.line_pipeline);
            pass.set_vertex_buffer(0, lines.slice(..));
            pass.draw(0..line_count, 0..1);
            if !grains.is_empty() {
                pass.set_pipeline(&self.grain_pipeline);
                pass.set_vertex_buffer(0, self.instances.slice(..bytes.len() as u64));
                pass.draw(0..6, 0..grains.len() as u32);
            }
        }
        self.queue.submit([encoder.finish()]);
        self.device.poll(wgpu::Maintain::Wait);
        started.elapsed().as_secs_f64() * 1e3
    }

    /// Copy the last drawn frame out as RGBA rows.
    pub fn read_frame(&self, out: &mut Vec<u8>) {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture { texture: &self.target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::ImageCopyBuffer {
                buffer: &self.readback,
                layout: wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(WIDTH * 4), rows_per_image: Some(HEIGHT) },
            },
            wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let slice = self.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map failed"));
        self.device.poll(wgpu::Maintain::Wait);
        out.clear();
        out.extend_from_slice(&slice.get_mapped_range());
        self.readback.unmap();
    }
}

pub fn ass_time(centiseconds: u64) -> String {
    let cs = centiseconds % 100;
    let s = centiseconds / 100;
    format!("{}:{:02}:{:02}.{cs:02}", s / 3600, (s / 60) % 60, s % 60)
}

pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
