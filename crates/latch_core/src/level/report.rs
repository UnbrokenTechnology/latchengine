//! The level in floating point, for drawing, tools and tests. Nothing in the
//! simulation reads it.
use super::{
    geometry::{Bounds, Contact, Solid, UNIT_STEPS, WHOLE},
    Body, SCALE,
};
use glam::{DMat3, DVec3};

/// A length in engine units as the level's whole number.
pub fn steps(units: f64) -> i64 {
    (units * UNIT_STEPS as f64).round() as i64
}
/// A place in engine units as the level's whole numbers.
pub fn place(units: DVec3) -> [i64; 3] {
    units.to_array().map(steps)
}
/// A length in engine units.
pub fn units(steps: i64) -> f64 {
    steps as f64 / UNIT_STEPS as f64
}
/// A moment, cosine or part of a normal as a number up to one.
pub fn share(whole: i64) -> f64 {
    whole as f64 / WHOLE as f64
}
fn vector(place: [i64; 3]) -> DVec3 {
    DVec3::from_array(place.map(units))
}

impl Bounds {
    pub fn from_units(lo: DVec3, hi: DVec3) -> Self {
        Self { lo: place(lo), hi: place(hi) }
    }
    /// Lowest and highest corner in engine units.
    pub fn corners(self) -> (DVec3, DVec3) {
        (vector(self.lo), vector(self.hi))
    }
}
impl Solid {
    /// Centre, orthonormal local axes and half extents in engine units.
    pub fn frame(&self) -> (DVec3, DMat3, DVec3) {
        let axes = self.axes.map(|axis| DVec3::from_array(axis.map(share)));
        (vector(self.center), DMat3::from_cols(axes[0], axes[1], axes[2]), vector(self.half))
    }
    /// Gap in engine units between the surface and an upright capsule; the
    /// position, half its straight part and radius are in engine units too.
    pub fn gap(&self, position: DVec3, segment: f64, radius: f64) -> f64 {
        units(self.contact(place(position), steps(segment), steps(radius)).gap)
    }
}
impl Contact {
    pub fn direction(&self) -> DVec3 {
        DVec3::from_array(self.normal.map(share))
    }
}
impl Body {
    /// Authored radius and half height in metres, including rounded ends.
    pub fn dimensions(self) -> (f64, f64) {
        let metres = |units: i32| f64::from(units) / SCALE;
        (metres(self.radius), metres(self.half_segment + self.radius))
    }
}
