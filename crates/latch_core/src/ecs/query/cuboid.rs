//! A box at any angle with its exact ray test, in whole numbers.

use super::bounds::Bounds;
use super::leaf::Leaf;
use super::Ray;
use crate::Key;

const STEPS: i128 = Ray::STEPS as i128;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Cuboid {
    key: Key,
    center: [i32; 3],
    /// Full side lengths.
    size: [i32; 3],
    /// The directions of its sides, each `scale` long.
    axes: [[i64; 3]; 3],
    scale: i64,
}

impl Cuboid {
    /// `rotation` is a quaternion (x, y, z, w) of any length. Its matrix
    /// times its squared length has whole numbers only, so none is rounded.
    pub fn new(key: Key, center: [i32; 3], size: [i32; 3], rotation: [i32; 4]) -> Self {
        let mut q = rotation.map(i64::from);
        // Saved boxes have length 10^9 and stay as they are.
        while q.iter().any(|a| a.abs() > 1 << 30) {
            q = q.map(|a| a / 2);
        }
        let [x, y, z, w] = q;
        let (axes, scale) = if [x, y, z] == [0; 3] {
            ([[1, 0, 0], [0, 1, 0], [0, 0, 1]], 1)
        } else {
            let (xx, yy, zz, ww) = (x * x, y * y, z * z, w * w);
            let axes = [
                [ww + xx - yy - zz, 2 * (x * y + w * z), 2 * (x * z - w * y)],
                [2 * (x * y - w * z), ww - xx + yy - zz, 2 * (y * z + w * x)],
                [2 * (x * z + w * y), 2 * (y * z - w * x), ww - xx - yy + zz],
            ];
            (axes, xx + yy + zz + ww)
        };
        Self {
            key,
            center,
            size,
            axes,
            scale,
        }
    }

    /// `v` along its sides, times `scale`: below 2^96.
    fn along(&self, v: [i64; 3]) -> [i128; 3] {
        self.axes
            .map(|axis| (0..3).map(|i| i128::from(axis[i]) * i128::from(v[i])).sum())
    }
}

impl Leaf for Cuboid {
    fn key(&self) -> Key {
        self.key
    }

    fn center(&self) -> [i32; 3] {
        self.center
    }

    fn bounds(&self) -> Bounds {
        let twice = 2 * i128::from(self.scale);
        let reach = std::array::from_fn(|i| {
            let sum: i128 = (0..3)
                .map(|side| i128::from(self.axes[side][i].abs()) * i128::from(self.size[side]))
                .sum();
            -(-sum).div_euclid(twice) as i64
        });
        Bounds::around(self.center, reach)
    }

    fn first_hit(&self, ray: &Ray, from: i64) -> Option<i64> {
        let m = self.along(std::array::from_fn(|i| {
            ray.from[i] - i64::from(self.center[i])
        }));
        let d = self.along(ray.travel);
        let (mut enter, mut leave) = (i128::from(from), STEPS);
        for i in 0..3 {
            // Inside while |2 (m + d * step / STEPS)| <= side.
            let side = i128::from(self.size[i]) * i128::from(self.scale);
            if d[i] == 0 {
                if 2 * m[i].abs() > side {
                    return None;
                }
                continue;
            }
            // Mirrored so that it moves up.
            let (m, d) = (2 * m[i] * d[i].signum(), 2 * d[i].abs());
            enter = enter.max(-((side + m) * STEPS).div_euclid(d));
            leave = leave.min(((side - m) * STEPS).div_euclid(d));
        }
        (enter <= leave).then_some(enter as i64)
    }

    fn touches(&self, point: [i32; 3], reach: i32) -> bool {
        let m = self.along(std::array::from_fn(|i| {
            i64::from(point[i]) - i64::from(self.center[i])
        }));
        // How far outside each pair of faces, in 1/256 unit, rounded up.
        let scale = i128::from(self.scale);
        let outside: i128 = (0..3)
            .map(|i| {
                let twice = 2 * m[i].abs() - i128::from(self.size[i]) * scale;
                let gap = -(-twice.max(0) * 128).div_euclid(scale);
                gap * gap
            })
            .sum();
        outside <= (i128::from(reach) * 256).pow(2)
    }
}
