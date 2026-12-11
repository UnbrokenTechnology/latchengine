// PoC 4: Entity Query System - Falling Sand
//
// Goals:
// - Sand particles that push each other apart on collision
// - Collision through the engine's region resolver (latch_core::collision):
//   regions of ~1,000 grains solved in L1-sized buffers, in parallel
//
// Run: cargo run --release --example poc4_falling_sand [-- --grains N --cols N]
//      add `--headless T` to run T ticks without a window and print timings
//
// Success Criteria:
// - 10,000+ sand particles
// - Smooth 60 FPS with collision detection
// - Particles never overlap
// - Query performance scales better than O(n²)

use latch_core::collision::{
    measure_penetration, BoxWalls, GrainComponents, GrainMotion, RegionResolver,
    ResolverConfig, ResolverStats, SphereParams,
};
use latch_core::define_component;
use latch_core::ecs::{ComponentId, SystemDescriptor, SystemHandle, World};
use latch_core::spawn;
use latch_core::time::SimulationTime;
use latch_metrics::{FrameTimer, SystemProfiler};

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

use std::sync::Arc;
use wgpu;
use wgpu::util::DeviceExt;

// ============================================================================
// Components
// ============================================================================

const UNITS_PER_METER: i32 = 100_000;
const UNITS_PER_NDC: i32 = 2 * UNITS_PER_METER;
const PARTICLE_RADIUS: i32 = 1000; // 5 mm radius particles
const PARTICLE_DIAMETER: i32 = PARTICLE_RADIUS * 2;
const FLOOR_Y: i32 = -UNITS_PER_NDC / 2; // keep pile within view
const COLLISION_ITERATIONS: usize = 10;
const AXIS_JITTER_EPSILON: f32 = 0.000_1;
const AXIS_JITTER_PUSH: f32 = 1.0;
const COLLISION_LINEAR_DAMPING: f32 = 0.96;
const COLLISION_TANGENT_FRICTION: f32 = 0.2;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Position {
    x: i32,
    y: i32,
}
define_component!(Position, 1, "Position");

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Velocity {
    x: i16,
    y: i16,
}
define_component!(Velocity, 2, "Velocity");

#[derive(Clone, Copy, Debug)]
struct Color {
    r: u8,
    g: u8,
    b: u8,
}
define_component!(Color, 3, "Color");

/// Tells the engine's region resolver which components are a grain's state.
/// The resolver is 3D; this demo is 2D, so z is locked at 0 here (loaded as
/// 0, dropped on store, and the box walls allow only z = 0).
struct SandGrain;

impl GrainComponents for SandGrain {
    type Position = Position;
    type Velocity = Velocity;

    fn load(position: Position, velocity: Velocity) -> GrainMotion {
        GrainMotion {
            pos: [position.x, position.y, 0],
            vel: [velocity.x, velocity.y, 0],
        }
    }

    fn store(motion: GrainMotion) -> (Position, Velocity) {
        (
            Position { x: motion.pos[0], y: motion.pos[1] },
            Velocity { x: motion.vel[0], y: motion.vel[1] },
        )
    }
}

/// The sand contact model (f32 maths for now; fixed point is the target).
fn sand_sphere_params() -> SphereParams {
    let side = UNITS_PER_NDC - PARTICLE_RADIUS;
    SphereParams {
        diameter: PARTICLE_DIAMETER,
        walls: BoxWalls {
            min: [-side, FLOOR_Y + PARTICLE_RADIUS, 0],
            max: [side, i32::MAX, 0],
        },
        linear_damping: COLLISION_LINEAR_DAMPING,
        tangent_friction: COLLISION_TANGENT_FRICTION,
        axis_jitter_epsilon: AXIS_JITTER_EPSILON,
        axis_jitter_push: AXIS_JITTER_PUSH,
    }
}

// ============================================================================
// Systems
// ============================================================================

struct MovementSystem {
    #[allow(dead_code)]
    handle: SystemHandle,
    component_filter: Vec<ComponentId>,
}

impl MovementSystem {
    fn new(world: &mut World) -> Self {
        let descriptor = SystemDescriptor::new("movement")
            .reads([Position::ID, Velocity::ID])
            .writes([Position::ID, Velocity::ID]);

        let component_filter = descriptor.all_components().to_vec();
        let handle = world
            .register_system(descriptor)
            .expect("failed to register movement system");

        Self {
            handle,
            component_filter,
        }
    }

    fn run(&mut self, world: &mut World) {
        const GRAVITY: i16 = -50; // Downward acceleration

        world.for_each(&self.component_filter, |storage| {
            let page_count = {
                let column = storage
                    .column(Position::ID)
                    .expect("position column missing");
                column.page_count()
            };
            for page_idx in 0..page_count {
                let range = {
                    let column = storage
                        .column(Position::ID)
                        .expect("position column missing");
                    column.page_range(page_idx)
                };
                if range.is_empty() {
                    continue;
                }

                let (pos_col, vel_col) = storage
                    .columns_mut_pair(Position::ID, Velocity::ID)
                    .expect("archetype missing position/velocity columns");

                let (pos_read, pos_write) = pos_col
                    .slice_rw_typed::<Position>(range.clone())
                    .expect("position tile slice");
                let (vel_read, vel_write) = vel_col
                    .slice_rw_typed::<Velocity>(range.clone())
                    .expect("velocity tile slice");

                for i in 0..pos_read.len() {
                    let src_pos = pos_read[i];
                    let src_vel = vel_read[i];

                    let mut pos_x = src_pos.x as f32;
                    let mut pos_y = src_pos.y as f32;
                    let mut vel_x = src_vel.x as f32;
                    let mut vel_y_f = src_vel.y as f32;

                    vel_y_f = (vel_y_f + GRAVITY as f32).max(-10_000.0);
                    vel_y_f = vel_y_f.clamp(
                        -(PARTICLE_DIAMETER - 1) as f32,
                        (PARTICLE_DIAMETER - 1) as f32,
                    );

                    pos_x += vel_x;
                    pos_y += vel_y_f;

                    let horizontal_bound = (UNITS_PER_NDC - PARTICLE_RADIUS) as f32;
                    let floor = (FLOOR_Y + PARTICLE_RADIUS) as f32;

                    if pos_x < -horizontal_bound {
                        pos_x = -horizontal_bound;
                        vel_x = 0.0;
                    } else if pos_x > horizontal_bound {
                        pos_x = horizontal_bound;
                        vel_x = 0.0;
                    }

                    if pos_y < floor {
                        let penetration = floor - pos_y;
                        pos_y = floor;
                        if penetration > 0.0 && vel_y_f < 0.0 {
                            vel_y_f = 0.0;
                        }
                    }

                    let new_x = pos_x.round() as i32;
                    let new_y = pos_y.round() as i32;
                    let new_vel_x = vel_x.round() as i32;
                    let new_vel_y = vel_y_f.round() as i32;

                    pos_write[i] = Position { x: new_x, y: new_y };
                    vel_write[i] = Velocity {
                        x: new_vel_x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                        y: new_vel_y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    };
                }
            }
        });
    }
}

/// Collision: the engine's region resolver (reads current, writes next).
struct CollisionSystem {
    #[allow(dead_code)]
    handle: SystemHandle,
    resolver: RegionResolver,
}

impl CollisionSystem {
    fn new(world: &mut World, iterations: usize) -> Self {
        let descriptor = SystemDescriptor::new("collision")
            .reads([Position::ID, Velocity::ID])
            .writes([Position::ID, Velocity::ID]);
        let handle = world
            .register_system(descriptor)
            .expect("failed to register collision system");
        let config = ResolverConfig {
            iterations: iterations.max(1),
            ..ResolverConfig::default()
        };
        Self {
            handle,
            resolver: RegionResolver::new(sand_sphere_params(), config),
        }
    }

    fn run(&mut self, world: &mut World) -> ResolverStats {
        self.resolver
            .run::<SandGrain>(world)
            .expect("collision resolver failed")
    }
}

// ============================================================================
// Renderer
// ============================================================================

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct InstanceData {
    position: [i32; 2],
    velocity: [i16; 2], // Add velocity for shader compatibility
    color: [u8; 4],
    radius: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    interpolation_alpha: f32,
    dt: f32,
    _padding: [f32; 2],
}

struct ParticleRenderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    #[allow(dead_code)]
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    instance_buffer: wgpu::Buffer,
    instance_buffer_capacity: usize,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
}

impl ParticleRenderer {
    async fn new(window: Arc<Window>) -> Self {
        let size = window.inner_size();

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });

        let surface = instance.create_surface(window.clone()).unwrap();

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .unwrap();

        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: None,
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::default(),
                    memory_hints: wgpu::MemoryHints::default(),
                },
                None,
            )
            .await
            .unwrap();

        let surface_caps = surface.get_capabilities(&adapter);
        let surface_format = surface_caps.formats[0];

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width,
            height: size.height,
            present_mode: wgpu::PresentMode::Immediate,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Particle Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/sand_circle.wgsl").into()),
        });

        // Create uniform buffer
        let uniforms = Uniforms {
            interpolation_alpha: 0.0,
            dt: 0.0,
            _padding: [0.0, 0.0],
        };

        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Uniform Buffer"),
            contents: bytemuck::cast_slice(&[uniforms]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        // Create bind group layout for uniforms
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Uniform Bind Group Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Uniform Bind Group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Render Pipeline Layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Render Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<InstanceData>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            2 => Sint32x2,   // position
                            3 => Snorm16x2,  // velocity
                            4 => Unorm8x4,   // color
                            5 => Float32     // radius
                        ],
                    },
                ],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview: None,
            cache: None,
        });

        let quad_vertices = [
            Vertex {
                position: [-1.0, -1.0],
                uv: [-1.0, -1.0],
            },
            Vertex {
                position: [1.0, -1.0],
                uv: [1.0, -1.0],
            },
            Vertex {
                position: [1.0, 1.0],
                uv: [1.0, 1.0],
            },
            Vertex {
                position: [-1.0, -1.0],
                uv: [-1.0, -1.0],
            },
            Vertex {
                position: [1.0, 1.0],
                uv: [1.0, 1.0],
            },
            Vertex {
                position: [-1.0, 1.0],
                uv: [-1.0, 1.0],
            },
        ];

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Vertex Buffer"),
            contents: bytemuck::cast_slice(&quad_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let initial_capacity = 1024;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Instance Buffer"),
            size: (std::mem::size_of::<InstanceData>() * initial_capacity) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            vertex_buffer,
            instance_buffer,
            instance_buffer_capacity: initial_capacity,
            uniform_buffer,
            uniform_bind_group,
        }
    }

    fn render(&mut self, world: &World) -> Result<usize, wgpu::SurfaceError> {
        let mut instance_data: Vec<InstanceData> = Vec::new();

        let position_archs = world.archetypes_with(Position::ID);
        let color_archs = world.archetypes_with(Color::ID);

        for &arch_id in position_archs {
            if !color_archs.contains(&arch_id) {
                continue;
            }

            if let Some(storage) = world.storage(arch_id) {
                let positions_col = storage.column(Position::ID).expect("position column");
                let colors_col = storage.column(Color::ID).expect("color column");

                for page_idx in 0..positions_col.page_count() {
                    let range = positions_col.page_range(page_idx);
                    if range.is_empty() {
                        continue;
                    }

                    let start = range.start;
                    let end = range.end;

                    let positions = positions_col
                        .slice_read_typed::<Position>(start..end)
                        .expect("position slice");
                    let colors = colors_col
                        .slice_read_typed::<Color>(start..end)
                        .expect("color slice");
                    let velocities = storage
                        .column(Velocity::ID)
                        .ok()
                        .and_then(|col| col.slice_read_typed::<Velocity>(start..end).ok());

                    for i in 0..positions.len() {
                        let velocity = velocities
                            .as_ref()
                            .map(|slice| slice[i])
                            .unwrap_or(Velocity { x: 0, y: 0 });
                        instance_data.push(InstanceData {
                            position: [positions[i].x, positions[i].y],
                            velocity: [velocity.x, velocity.y],
                            color: [colors[i].r, colors[i].g, colors[i].b, 255],
                            radius: PARTICLE_RADIUS as f32,
                        });
                    }
                }
            }
        }

        let instance_count = instance_data.len();

        if instance_count > self.instance_buffer_capacity {
            let new_capacity = instance_count.next_power_of_two();
            self.instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Instance Buffer"),
                size: (std::mem::size_of::<InstanceData>() * new_capacity) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.instance_buffer_capacity = new_capacity;
        }

        if !instance_data.is_empty() {
            self.queue.write_buffer(
                &self.instance_buffer,
                0,
                bytemuck::cast_slice(&instance_data),
            );
        }

        // Update uniforms (no interpolation for this demo)
        let uniforms = Uniforms {
            interpolation_alpha: 0.0,
            dt: 0.0,
            _padding: [0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.uniform_buffer, 0, bytemuck::cast_slice(&[uniforms]));

        let output = self.surface.get_current_texture()?;
        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Render Encoder"),
            });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.05,
                            g: 0.05,
                            b: 0.05,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });

            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            render_pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
            render_pass.draw(0..6, 0..(instance_count as u32));
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        output.present();

        Ok(instance_count)
    }
}

// ============================================================================
// Application
// ============================================================================

struct App {
    window: Option<Arc<Window>>,
    renderer: Option<ParticleRenderer>,
    world: World,
    movement: MovementSystem,
    collision: CollisionSystem,
    last_collision: ResolverStats,
    time: SimulationTime,
    frame_timer: FrameTimer,
    profiler: SystemProfiler,
    last_print: std::time::Instant,
}

/// Command line: `--grains N` (default 10000), `--cols N` (default 50),
/// `--headless T` (run T ticks without a window and print timings).
struct Options {
    grains: usize,
    cols: usize,
    headless_ticks: Option<usize>,
}

impl Options {
    fn from_args() -> Self {
        let args: Vec<String> = std::env::args().collect();
        let value = |flag: &str| {
            args.iter()
                .position(|a| a == flag)
                .and_then(|i| args.get(i + 1))
                .and_then(|v| v.parse::<usize>().ok())
        };
        Self {
            grains: value("--grains").unwrap_or(10_000),
            cols: value("--cols").unwrap_or(50).max(1),
            headless_ticks: value("--headless"),
        }
    }
}

/// Sand in a rectangular column `cols` wide rising from the floor, one
/// particle gap apart, so rows build upward and keep pouring in.
fn spawn_sand(world: &mut World, grains: usize, cols: usize) {
    let spacing = PARTICLE_DIAMETER * 2;
    let start_x = -(cols as i32 * spacing) / 2;
    for i in 0..grains {
        let (row, col) = ((i / cols) as i32, (i % cols) as i32);
        let pos = Position {
            x: start_x + col * spacing,
            y: (FLOOR_Y + PARTICLE_RADIUS) + row * spacing,
        };
        let hue = (i % 100) as i32;
        let color = Color {
            r: ((hue * 255) / 100) as u8,
            g: 127,
            b: (((100 - hue) * 255) / 100) as u8,
        };
        spawn!(world, pos, Velocity { x: 0, y: 0 }, color);
    }
}

impl App {
    fn new(options: &Options) -> Self {
        let mut world = World::new();
        spawn_sand(&mut world, options.grains, options.cols);
        let movement = MovementSystem::new(&mut world);
        let collision = CollisionSystem::new(&mut world, COLLISION_ITERATIONS);

        Self {
            window: None,
            renderer: None,
            world,
            movement,
            collision,
            last_collision: ResolverStats::default(),
            time: SimulationTime::new(),
            frame_timer: FrameTimer::new(60),
            profiler: SystemProfiler::new(),
            last_print: std::time::Instant::now(),
        }
    }

    fn tick(&mut self) {
        self.frame_timer.begin();

        self.profiler.time_system("movement", || {
            self.movement.run(&mut self.world);
        });
        // Movement wrote the next buffer; make it current for collision.
        self.world.swap_buffers();

        let mut stats = ResolverStats::default();
        self.profiler.time_system("collision", || {
            stats = self.collision.run(&mut self.world);
        });
        self.last_collision = stats;
        // Collision wrote the next buffer; commit it.
        self.world.swap_buffers();
    }

    /// Run `ticks` ticks without a window; print tick times and overlap.
    fn run_headless(&mut self, ticks: usize) {
        let threads = rayon::current_num_threads();
        println!(
            "headless: {} grains, {ticks} ticks, {threads} threads, {COLLISION_ITERATIONS} iterations",
            self.world.entity_count()
        );
        let mut window = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0usize);
        let report_every = (ticks / 10).max(1);
        for tick in 1..=ticks {
            let started = std::time::Instant::now();
            self.tick();
            let elapsed = started.elapsed();
            window = (window.0 + elapsed, window.1.max(elapsed), window.2 + 1);
            if tick % report_every == 0 {
                let s = self.last_collision;
                let per_tick = |name: &str| {
                    self.profiler.get_timing(name).as_secs_f64() * 1e3 / window.2 as f64
                };
                println!(
                    "tick {tick:>6}: avg {:6.2} ms (movement {:5.2}, collision {:6.2}), max {:6.2} ms | contacts {:>8}, regions {:>5}, halo {:>7}",
                    window.0.as_secs_f64() * 1e3 / window.2 as f64,
                    per_tick("movement"),
                    per_tick("collision"),
                    window.1.as_secs_f64() * 1e3,
                    s.contacts,
                    s.regions,
                    s.halo_grains
                );
                self.profiler.reset();
                window = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0);
            }
        }
        match measure_penetration::<SandGrain>(&self.world, PARTICLE_DIAMETER) {
            Ok(r) => println!(
                "overlap after tick {ticks}: {} pairs, total {:.0} units, max {:.0} units (diameter {PARTICLE_DIAMETER})",
                r.overlapping_pairs, r.total, r.max
            ),
            Err(e) => println!("overlap measure failed: {e}"),
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let window_attrs = Window::default_attributes().with_title("PoC 4: Falling Sand");
            let window = Arc::new(event_loop.create_window(window_attrs).unwrap());

            let renderer = pollster::block_on(ParticleRenderer::new(window.clone()));

            self.window = Some(window);
            self.renderer = Some(renderer);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                let ticks = self.time.update();
                for _ in 0..ticks {
                    self.tick();
                }

                if let Some(renderer) = &mut self.renderer {
                    self.profiler.time_system("render", || {
                        match renderer.render(&self.world) {
                            Ok(instance_count) => {
                                // Success
                                let _ = instance_count;
                            }
                            Err(wgpu::SurfaceError::Lost) => {
                                // Reconfigure surface
                            }
                            Err(wgpu::SurfaceError::OutOfMemory) => {
                                event_loop.exit();
                            }
                            Err(e) => eprintln!("Render error: {:?}", e),
                        }
                    });
                }

                self.frame_timer.end();

                // Print metrics every 2 seconds
                if self.last_print.elapsed() >= std::time::Duration::from_secs(2) {
                    self.last_print = std::time::Instant::now();

                    println!("\n=== Performance Metrics ===");
                    println!(
                        "FPS: {:.1} ({:.2} ms avg)",
                        self.frame_timer.fps(),
                        self.frame_timer.frame_time_ms()
                    );

                    println!("Entities: {}", self.world.entity_count());

                    let movement_ms = self.profiler.get_timing("movement").as_secs_f64() * 1000.0;
                    let collision_ms = self.profiler.get_timing("collision").as_secs_f64() * 1000.0;
                    let render_ms = self.profiler.get_timing("render").as_secs_f64() * 1000.0;
                    println!(
                        "Systems: movement={:.2}ms, collision={:.2}ms, render={:.2}ms",
                        movement_ms, collision_ms, render_ms
                    );
                    let s = self.last_collision;
                    println!(
                        "Collision: contacts={}, regions={}, halo grains={}, largest region={}",
                        s.contacts, s.regions, s.halo_grains, s.largest_region
                    );

                    self.profiler.reset();
                }

                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

// ============================================================================
// Main
// ============================================================================

fn main() {
    let options = Options::from_args();
    let mut app = App::new(&options);
    if let Some(ticks) = options.headless_ticks {
        app.run_headless(ticks);
        return;
    }
    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(ControlFlow::Poll);
    event_loop.run_app(&mut app).unwrap();
}
