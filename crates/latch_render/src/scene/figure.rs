use super::*;
use crate::walking::Pose;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Joint {
    Pelvis,
    Torso,
    Head,
    Thigh(Side),
    Shin(Side),
    Foot(Side),
}

/// Shape offsets in metres. Upper body offsets start at the pelvis, limb
/// offsets at segment centres (+Y toward the hip), foot offsets at the sole.
/// Local +Z faces forward. Multiple parts can share a joint.
#[derive(Default)]
pub struct Figure {
    parts: Vec<(Joint, Vec3, Shape)>,
    length: Option<f64>,
    spacing: Option<f64>,
}
impl Figure {
    pub fn hip_spacing(&mut self, metres: f64) {
        self.spacing = Some(metres);
    }
    pub(super) fn fit(&self, length: f64) -> Result<crate::walking::Fit, InvalidSize> {
        let mut fit = crate::walking::Fit::new(length);
        if let Some(width) = self.spacing {
            if !width.is_finite() || width <= 0. || width > 2. * length {
                return Err(InvalidSize);
            }
            fit.hip_offset = width * 0.5;
        }
        for (joint, offset, shape) in &self.parts {
            // The hemisphere of a capsule continues below its end joint.
            if matches!(joint, Joint::Shin(_)) && matches!(shape.kind, Primitive::Capsule) {
                fit.ankle = fit.ankle.max(f64::from(shape.size.x * 0.5));
            }
            if matches!(joint, Joint::Foot(_)) {
                let extent = Mat3::from_quat(shape.rotation).abs() * (shape.size * 0.5);
                fit.half_sole = fit.half_sole.max(f64::from(offset.z.abs() + extent.z));
            }
        }
        Ok(fit)
    }
    pub fn leg_length(&mut self, length: f64) {
        self.length = Some(length);
    }
    pub fn part(&mut self, joint: Joint, offset: (f64, f64, f64), shape: Shape) {
        self.parts
            .push((joint, DVec3::from(offset).as_vec3(), shape));
    }
    pub(super) fn measure(&self) -> Result<f64, InvalidSize> {
        for (_, offset, shape) in &self.parts {
            shape.validate()?;
            if !offset.is_finite() {
                return Err(InvalidSize);
            }
        }
        if let Some(length) = self.length {
            return Ok(length);
        }
        let segment = |joint| {
            self.parts.iter().find(|part| part.0 == joint).map(|part| {
                let shape = part.2;
                if matches!(shape.kind, Primitive::Capsule) {
                    shape.size.y - shape.size.x
                } else {
                    shape.size.y
                }
            })
        };
        for side in [Side::Left, Side::Right] {
            if let (Some(thigh), Some(shin)) =
                (segment(Joint::Thigh(side)), segment(Joint::Shin(side)))
            {
                return Ok(f64::from(thigh + shin));
            }
        }
        Err(InvalidSize)
    }
    pub(super) fn mannequin(length: f64, colour: u32) -> Self {
        let mut figure = Self::default();
        figure.leg_length(length);
        let scale = length as f32;
        let dark = 0x213248;
        figure.part(
            Joint::Torso,
            (0., 0.265 * length, 0.),
            Shape::capsule(0.206 * scale, 0.69 * scale, colour),
        );
        figure.part(
            Joint::Head,
            (0., 0.775 * length, 0.),
            Shape::sphere(0.18 * scale, 0xffcd92),
        );
        figure.part(
            Joint::Head,
            (0., 0.79 * length, 0.15 * length),
            Shape::cuboid((0.24 * scale, 0.075 * scale, 0.08 * scale), dark),
        );
        for side in [Side::Left, Side::Right] {
            figure.part(
                Joint::Thigh(side),
                (0., 0., 0.),
                Shape::capsule(0.085 * scale, 0.67 * scale, dark),
            );
            figure.part(
                Joint::Shin(side),
                (0., 0., 0.),
                Shape::capsule(0.065 * scale, 0.63 * scale, colour),
            );
            figure.part(
                Joint::Foot(side),
                (0., 0.052 * length, 0.),
                Shape::cuboid((0.135 * scale, 0.104 * scale, 0.208 * scale), dark),
            );
        }
        figure
    }
    pub(super) fn draw(&self, pose: Pose, draw: &mut impl FnMut(Vec3, Quat, Shape)) {
        let facing =
            |direction: DVec3| Quat::from_rotation_y(direction.x.atan2(direction.z) as f32);
        let yaw = facing(pose.forward);
        let segment = |top: DVec3, bottom: DVec3| {
            let axis = (top - bottom).as_vec3().normalize_or_zero();
            (
                ((top + bottom) * 0.5).as_vec3(),
                Quat::from_rotation_arc(Vec3::Y, axis) * yaw,
            )
        };
        let limbs = pose.legs.map(|leg| {
            let ankle = leg.foot + DVec3::Y * pose.ankle_height();
            [
                segment(leg.hip, leg.knee),
                segment(leg.knee, ankle),
                (
                    leg.foot.as_vec3(),
                    Quat::from_rotation_arc(Vec3::Y, leg.normal.as_vec3()) * facing(leg.heading),
                ),
            ]
        });
        for &(joint, offset, shape) in &self.parts {
            let (origin, rotation) = match joint {
                Joint::Pelvis | Joint::Torso | Joint::Head => (pose.hips.as_vec3(), yaw),
                Joint::Thigh(side) => limbs[side as usize][0],
                Joint::Shin(side) => limbs[side as usize][1],
                Joint::Foot(side) => limbs[side as usize][2],
            };
            let (offset, local) = if let Some((height, angle)) = shape.swing {
                let pivot = Vec3::Y * height;
                let swing = ((pose.legs[0].foot - pose.legs[1].foot).dot(pose.forward)
                    / pose.length)
                    .clamp(-1., 1.) as f32;
                let turn = Quat::from_rotation_x(swing * angle);
                (pivot + turn * (offset - pivot), turn * shape.rotation)
            } else {
                (offset, shape.rotation)
            };
            draw(origin + rotation * offset, rotation * local, shape);
        }
    }
}
