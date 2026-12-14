//! Shared unit solids, built once per device. Y is the axis of revolution.
use glam::Vec3;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::ops::Range;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    p: [f32; 3],
    n: [f32; 3],
}

#[derive(Default)]
struct Geometry {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}
impl Geometry {
    fn vertex(&mut self, p: Vec3, n: Vec3) -> u32 {
        self.vertices.push(Vertex {
            p: p.to_array(),
            n: n.to_array(),
        });
        self.vertices.len() as u32 - 1
    }
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.indices.extend([a, b, c, c, b, d]);
    }
    fn cube(&mut self) {
        for n in [
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            Vec3::NEG_X,
            Vec3::NEG_Y,
            Vec3::NEG_Z,
        ] {
            let u = Vec3::new(n.z, n.x, n.y);
            let v = n.cross(u);
            let start = self.vertices.len() as u32;
            for q in [-u - v, u - v, -u + v, u + v] {
                self.vertex((n + q) * 0.5, n);
            }
            self.quad(start, start + 1, start + 2, start + 3);
        }
    }
    fn lathe(&mut self, rings: &[(f32, f32, f32, f32)]) {
        const N: u32 = 24;
        let start = self.vertices.len() as u32;
        for (i, &(r, y, nr, ny)) in rings.iter().enumerate() {
            for j in 0..N {
                let (x, z) = (TAU * j as f32 / N as f32).sin_cos();
                self.vertex(Vec3::new(x * r, y, z * r), Vec3::new(x * nr, ny, z * nr));
                if i > 0 {
                    let base = start + (i as u32 - 1) * N;
                    let a = base + j;
                    let b = base + (j + 1) % N;
                    self.quad(a, b, a + N, b + N);
                }
            }
        }
    }
}

pub struct Meshes {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub ranges: [Range<u32>; 4],
}
impl Meshes {
    pub fn new(device: &wgpu::Device) -> Self {
        let mut g = Geometry::default();
        let ranges = std::array::from_fn(|i| {
            let start = g.indices.len() as u32;
            match i {
                0 => g.cube(),
                1 | 2 => {
                    let mut rings = Vec::new();
                    for side in [-1., 1.] {
                        for j in 0..=7 {
                            let a = if side < 0. { j - 7 } else { j };
                            let (y, r) = (a as f32 * FRAC_PI_2 / 7.).sin_cos();
                            // Capsule has two equators. Encode the hemisphere in position.y.
                            rings.push((
                                r * 0.5,
                                y * 0.5 + if i == 2 { side * 0.5 } else { 0. },
                                r,
                                y,
                            ));
                        }
                    }
                    g.lathe(&rings);
                }
                _ => g.lathe(&[
                    (0., -0.5, 0., -1.),
                    (0.5, -0.5, 0., -1.),
                    (0.5, -0.5, 1., 0.),
                    (0.5, 0.5, 1., 0.),
                    (0.5, 0.5, 0., 1.),
                    (0., 0.5, 0., 1.),
                ]),
            }
            start..g.indices.len() as u32
        });
        let buffer = |contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("unit solids"),
                contents,
                usage,
            })
        };
        Self {
            vertices: buffer(
                bytemuck::cast_slice(&g.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(bytemuck::cast_slice(&g.indices), wgpu::BufferUsages::INDEX),
            ranges,
        }
    }
}
