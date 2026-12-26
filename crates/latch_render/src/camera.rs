//! Y up, default camera looking along -Z. Both projections use WebGPU depth.
use glam::{Mat4, Vec3, Vec4};
use latch_core::game::Axis;

pub const MAP_SIZE: u32 = 2048;
pub const SHADOW_WIDTH: f32 = 36.;

#[derive(Clone, Copy)]
pub struct Lighting {
    pub sky: u32,
    pub ground: u32,
    pub sun_direction: [f32; 3],
    pub sun_strength: f32,
    pub ambient_strength: f32,
    pub fog_density: f32,
    pub shadows: bool,
}
impl Default for Lighting {
    fn default() -> Self {
        Self {
            sky: 0x5ec0fc,
            ground: 0xffcfaa,
            sun_direction: [-0.58, 1., 0.38],
            sun_strength: 0.88,
            ambient_strength: 1.,
            fog_density: 0.034,
            shadows: true,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Camera {
    yaw: f32,
    pitch: f32,
    pub distance: f32,
    pub target_height: f32,
    pub vertical_fov: f32,
    pub(crate) plane: Option<Axis>,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.,
            pitch: 16.,
            distance: 7.75,
            target_height: 1.58,
            vertical_fov: 49.,
            plane: None,
        }
    }
}
impl Camera {
    /// Angles in degrees. Positive yaw moves the eye toward +X.
    pub fn orbit(&mut self, yaw: f32, pitch: f32) {
        if self.plane.is_none() {
            self.yaw = (self.yaw + yaw).rem_euclid(360.);
            self.pitch = (self.pitch + pitch).clamp(6., 78.);
        }
    }
    pub fn heading(&self) -> f32 {
        match self.plane {
            Some(Axis::X) => 90.,
            Some(_) => 0.,
            None => self.yaw,
        }
    }

    /// Keep the station framing fixed and cap extreme perspective fields of view.
    pub(crate) fn viewport(&self, width: u32, height: u32) -> [f32; 4] {
        let (w, h) = (width as f32, height as f32);
        let ratio = if self.plane.is_some() {
            16. / 9.
        } else {
            (w / h).clamp(0.5, 3.)
        };
        let x = (h * ratio).min(w);
        let y = (w / ratio).min(h);
        [(w - x) * 0.5, (h - y) * 0.5, x, y]
    }

    pub(crate) fn view(&self, focus: Vec3, aspect: f32, half: Vec3) -> (Mat4, Vec3) {
        if let Some(axis) = self.plane {
            let (normal, up, w, h) = match axis {
                Axis::Z => (Vec3::Z, Vec3::Y, half.x, half.y),
                Axis::X => (Vec3::X, Vec3::Y, half.z, half.y),
                Axis::Y => (Vec3::Y, Vec3::NEG_Z, half.x, half.z),
            };
            let height = 2.25f32.min(h).min(w * 9. / 16.).max(0.00001);
            let y = height.max(height * 16. / 9. / aspect);
            let x = y * aspect;
            let eye = focus + normal * 32.;
            return (
                Mat4::orthographic_rh(-x, x, -y, y, 0.01, 100.) * Mat4::look_at_rh(eye, focus, up),
                eye,
            );
        }
        let (sx, cx) = self.yaw.to_radians().sin_cos();
        let (sy, cy) = self.pitch.to_radians().sin_cos();
        let aim = focus + Vec3::Y * self.target_height;
        let fov = self.vertical_fov.clamp(25., 90.).to_radians();
        // Pull back on narrow windows instead of stretching or cropping the player.
        let distance = self.distance.max(0.5) / aspect.min(1.);
        let eye = aim + distance * Vec3::new(sx * cy, sy, cx * cy);
        (
            Mat4::perspective_rh(fov, aspect, 0.06, 160. + distance)
                * Mat4::look_at_rh(eye, aim, Vec3::Y),
            eye,
        )
    }
}

/// Fixed light basis and world-space texel grid, independent of the eye's orbit.
pub(crate) fn light_matrix(focus: Vec3, sun: Vec3) -> Mat4 {
    let up = if sun.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let basis = Mat4::look_at_rh(Vec3::ZERO, -sun, up);
    let spacing = SHADOW_WIDTH / MAP_SIZE as f32;
    let center = (basis.transform_point3(focus) / spacing).round() * spacing;
    let r = SHADOW_WIDTH * 0.5;
    Mat4::orthographic_rh(-r, r, -r, r, 0., 160.)
        * Mat4::from_translation(-center - 80. * Vec3::Z)
        * basis
}

pub(crate) struct Frustum([Vec4; 6]);
impl Frustum {
    pub fn new(m: Mat4) -> Self {
        let [x, y, z, w] = m.transpose().to_cols_array_2d().map(Vec4::from);
        Self([w + x, w - x, w + y, w - y, z, w - z])
    }
    pub fn sees(&self, p: Vec3, half: Vec3) -> bool {
        self.0.iter().all(|plane| {
            let n = plane.truncate();
            n.dot(p) + plane.w + n.abs().dot(half) >= -0.000001
        })
    }
}

#[test]
fn physical_pixels_keep_the_same_plane_and_limit_extreme_perspective() {
    let mut c = Camera::default();
    assert_eq!(c.viewport(800, 800), [0., 0., 800., 800.]);
    for size in [(1, 2000), (4000, 1), (1, 1)] {
        let [_, _, w, h] = c.viewport(size.0, size.1);
        assert!((0.5..=3.).contains(&(w / h)));
    }
    c.plane = Some(Axis::Z);
    assert_eq!(c.viewport(800, 450), [0., 0., 800., 450.]);
    assert_eq!(c.viewport(1600, 900), [0., 0., 1600., 900.]);
    assert_eq!(c.viewport(800, 800), [0., 175., 800., 450.]);
    assert_eq!(c.viewport(1000, 450), [100., 0., 800., 450.]);
    assert!(c.viewport(1, 1)[3] > 0.);
}

#[test]
fn orbit_limits_and_sub_texel_shadow_stability() {
    let mut c = Camera::default();
    c.orbit(10., 1000.);
    assert_eq!(c.pitch, 78.);
    c.orbit(0., -1000.);
    assert_eq!(c.pitch, 6.);
    let sun = Vec3::from(Lighting::default().sun_direction).normalize();
    assert_eq!(
        light_matrix(Vec3::ZERO, sun),
        light_matrix(Vec3::splat(0.001), sun)
    );
}
