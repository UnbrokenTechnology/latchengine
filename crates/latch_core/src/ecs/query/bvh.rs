use super::cuboid::Cuboid;
use super::round::Round;
use super::tree::Tree;
use super::{CopyMargin, Extent, Located, Near, QueryView, Ray, RayHit, Rows, ViewSource};
use crate::collision::SphereBody;
use crate::ecs::{ColumnError, Component, ComponentId};
use crate::{Body, Key, LevelBox, Position};

/// A tree of shapes: "what does this ray hit", and "what is near" when
/// sizes differ much.
///
/// It holds every entity with the indexed position, as big as its [`Body`]
/// or [`SphereBody`] says (or a component added with
/// [`sized_by`](Self::sized_by)), and every [`LevelBox`]. An entity without
/// a size is a point: it can be near something, but no ray hits it, unless
/// [`with_radius`](Self::with_radius) gives one.
pub struct Bvh {
    round: Tree<Round>,
    boxes: Tree<Cuboid>,
    sizes: Vec<SizeReader>,
    radius: i32,
    margin: CopyMargin,
    /// Radius of the widest round shape; only known in debug builds.
    widest: i32,
}

/// Sets the sizes of a page of rows if they have the component.
struct SizeReader {
    component: ComponentId,
    read: fn(&Rows<'_>, &mut [Round]) -> Result<bool, ColumnError>,
}

impl SizeReader {
    fn of<S: Extent>() -> Self {
        Self {
            component: S::id(),
            read: |rows, out| {
                let Some(sizes) = rows.read::<S>()? else {
                    return Ok(false);
                };
                for (shape, size) in out.iter_mut().zip(sizes) {
                    let (radius, half_segment) = size.radius_and_half_segment();
                    (shape.radius, shape.half_segment) = (radius.max(0), half_segment.max(0));
                }
                Ok(true)
            },
        }
    }
}

impl Default for Bvh {
    fn default() -> Self {
        Self {
            round: Tree::default(),
            boxes: Tree::default(),
            sizes: vec![SizeReader::of::<Body>(), SizeReader::of::<SphereBody>()],
            radius: 0,
            margin: CopyMargin::default(),
            widest: 0,
        }
    }
}

impl Bvh {
    /// Also take sizes from `S`, before those known so far.
    pub fn sized_by<S: Extent>(mut self) -> Self {
        self.sizes.insert(0, SizeReader::of::<S>());
        self
    }

    /// Radius of entities without a size, in engine units.
    pub fn with_radius(mut self, radius: i32) -> Self {
        self.radius = radius.max(0);
        self
    }

    /// Number of shapes.
    pub fn len(&self) -> usize {
        self.round.len() + self.boxes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The first entity the ray meets. Of several at the same step, the one
    /// with the smallest key.
    pub fn first_hit(&self, ray: &Ray) -> Option<RayHit> {
        self.first_hit_where(ray, |_| true)
    }

    /// As `first_hit`, passing through what `accept` refuses, such as the
    /// one who shoots.
    pub fn first_hit_where(&self, ray: &Ray, accept: impl Fn(Key) -> bool) -> Option<RayHit> {
        self.check_ray(ray);
        let hit = self.boxes.first_hit(ray, None, &accept);
        let (step, key) = self.round.first_hit(ray, hit, &accept)?;
        Some(hit_at(ray, step, key))
    }

    /// Everything the ray meets, nearest first, then by key. `out` is
    /// cleared first; keep it to avoid allocations.
    pub fn hits(&self, ray: &Ray, out: &mut Vec<RayHit>) {
        self.check_ray(ray);
        out.clear();
        self.boxes
            .hits(ray, |step, key| out.push(hit_at(ray, step, key)));
        self.round
            .hits(ray, |step, key| out.push(hit_at(ray, step, key)));
        out.sort_unstable_by_key(|hit| (hit.step, hit.key));
    }

    /// Call `f` for every entity whose surface is within `radius` of
    /// `point`: level boxes first, then the others, each along a fixed curve
    /// through space. The order is the same on every server.
    pub fn for_each_near(&self, point: Position, radius: i32, mut f: impl FnMut(Near)) {
        if radius < 0 {
            return;
        }
        self.check_margin(i64::from(radius));
        let at = [point.x, point.y, point.z];
        self.boxes.near(at, radius, |leaf| f(near(at, leaf)));
        self.round.near(at, radius, |leaf| f(near(at, leaf)));
    }

    /// Copies are chosen by their center, so the widest body counts too.
    /// Level boxes are copied by their whole extent and do not.
    fn check_margin(&self, looks: i64) {
        self.margin.check(looks + i64::from(self.widest));
    }

    /// Servers divide the world along x and z only.
    fn check_ray(&self, ray: &Ray) {
        self.check_margin(ray.travel[0].abs().max(ray.travel[2].abs()));
    }
}

fn hit_at(ray: &Ray, step: i64, key: Key) -> RayHit {
    RayHit {
        key,
        step: step as u32,
        position: ray.at(step as u32),
    }
}

fn near(point: [i32; 3], leaf: &impl super::leaf::Leaf) -> Near {
    let [x, y, z] = leaf.center();
    let squared = |i: usize, c: i32| u128::from(point[i].abs_diff(c)).pow(2);
    Near {
        key: leaf.key(),
        position: Position { x, y, z },
        distance_squared: squared(0, x) + squared(1, y) + squared(2, z),
    }
}

impl<T: Located> QueryView<T> for Bvh {
    fn also_reads(&self) -> Vec<ComponentId> {
        let sizes = self.sizes.iter().map(|size| size.component);
        sizes.chain([LevelBox::id()]).collect()
    }

    fn build(&mut self, source: &ViewSource<'_>) -> Result<(), ColumnError> {
        let Self {
            round,
            boxes,
            sizes,
            radius,
            margin,
            widest,
        } = self;
        *margin = source.margin();
        round.build(|out| {
            source.gather::<T, _>(out, |rows, out| {
                let places = rows.read::<T>()?.unwrap_or(&[]);
                for ((shape, place), &key) in out.iter_mut().zip(places).zip(rows.keys()?) {
                    let p = place.position();
                    *shape = Round {
                        key,
                        center: [p.x, p.y, p.z],
                        radius: *radius,
                        half_segment: 0,
                    };
                }
                for size in sizes.iter() {
                    if (size.read)(rows, out)? {
                        break;
                    }
                }
                Ok(())
            })
        })?;
        if cfg!(debug_assertions) {
            *widest = round.leaves().iter().map(|r| r.radius).max().unwrap_or(0);
        }
        boxes.build(|out| {
            source.gather::<LevelBox, _>(out, |rows, out| {
                let found = rows.read::<LevelBox>()?.unwrap_or(&[]);
                for ((shape, level_box), &key) in out.iter_mut().zip(found).zip(rows.keys()?) {
                    let (center, size, rotation) = level_box.parts();
                    *shape = Cuboid::new(key, center, size, rotation);
                }
                Ok(())
            })
        })
    }
}
