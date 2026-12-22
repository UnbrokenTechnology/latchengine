# Solid levels

Run `cargo run --release -p latch_core --example solid_level` for a [headless walk](../crates/latch_core/examples/solid_level.rs). It prints integer coordinates, the support key and sleep state each tick. Its keys start at 1 so the example can print 0 for air. In the API, key zero is valid.

```rust
use latch_core::{Body, Game, Key, LevelBox, Position, Velocity};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut game = Game::new();
    game.spawn_box(Key(1), LevelBox::metres([0., -0.1, 0.], [12., 0.2, 8.])?)?;
    let player = Key(2);
    game.spawn_body(player, Position::metres(0., 0.9, 0.)?, Body::capsule(0.3, 1.8)?)?;
    game.spawn_body(Key(3), Position::metres(2., 3., 1.)?, Body::sphere(0.2)?)?;
    game.input(player, Velocity::metres_per_second(3., 0., 0.)?);
    game.step()?;
    if let Some(floor) = game.ground(player) {
        println!("Standing on {:?} with normal {:?}", floor.body, floor.normal);
    }
    Ok(())
}
```

Positions are centres. Box sizes are full lengths in metres. Add `.rotated([0., 0., 25.])?` to the box for a 25° ramp. The three angles apply around world X, Y and Z in that order. Capsule dimensions are radius and total height, including the rounded ends. Y is up.

## Use the pieces separately

A controller, AI, recorded script or network peer can supply the same desired velocity. The motion code only sees that velocity, the current centre, body settings and state, and an immutable scene.

- `level::geometry::Solid` prepares one box. Its `contact` and `cast` take native units and half the straight spine length. A sphere has a zero-length spine.
- `level::index::Index` builds a tree from solids. Use `visit` for a bounds query. Assign each solid a unique, stable number, including across copies.
- `level::motion::Scene` borrows the tree and optionally a second tree of copies. Use `sweep` for straight travel or `advance` for a complete tick. Carry the returned body forward so rest and stair transitions persist.
- `level::movement()` assembles these parts for the scheduler. Only the adapter maps entity keys to obstacle numbers. It reads desired velocity from Velocity and writes the resulting position, velocity and body. Game::new installs it. A host with its own schedule must select it explicitly.

```rust
use latch_core::{
    level::{geometry::Solid, index::Index, motion::Scene},
    Body, LevelBox, Position, Velocity,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let floor = LevelBox::metres([0., -0.1, 0.], [12., 0.2, 8.])?;
    let index = Index::new([Solid::new(7, floor)]);
    let scene = Scene::new(&index);
    let start = Position::metres(0., 0.9, 0.)?;
    let body = Body::capsule(0.3, 1.8)?.with_step_height(0.25)?;
    let desired = Velocity::metres_per_second(3., 0., 0.)?;
    let result = scene.advance(start, desired, body);
    assert_eq!(result.ground().unwrap().body, 7);
    assert!(result.hit().is_none());
    Ok(())
}
```

`Motion::ground()` and `Body::ground()` give the final physical contact number and normal if the contact passes the slope test. `Game::ground` returns the corresponding entity key. `Motion::hit()` and `Body::hit()` give the first blocking sweep contact during movement, preferring a non-walkable obstacle over a floor. They clear each tick. Recovery, stair probes and downhill snap do not count as hits.

## Controller contract

- The default game moves entities with `Position` and `Velocity` freely. Add a `Body` for level contacts and gravity. A custom schedule can include `latch_core::level::movement()` once in place of free movement. Use `Body::is_supported()` for standing, turning and jump permission. The last tick's result is in the component, so querying it needs no additional cast.
- Gravity starts at −9.81 m/s², rounded to −251 position units per 16 ms tick squared. Use `.with_gravity(-4.)?` or `.with_gravity(0.)?` on a body. A metre is 100,000 units. Keep a falling player's current velocity Y when updating X and Z. Supplying all three values replaces all three. Give a jump positive Y. The controller decides when a jump is allowed.
- `ground` is `Some` when a walkable surface supports the body at its final position. At a join, the more upward normal wins, then the smaller key. Change the 45° limit with `.with_slope_limit(35.)?`. A standing capsule holds still. Walking preserves horizontal speed on a grade and follows descending ground. Spheres slide under gravity.
- A grounded capsule can climb a 0.3 m step if there is headroom and space for its foot. Change that assistance with `.with_step_height(0.2)?`, or use zero to disable it. The solver sweeps up, across the requested distance and down. At an edge it checks the actual tread face and the rise between the contact points. A kerb, riser and tread can have different owners. On descent, following a steep edge requires another walkable tread within one step below it. At a cliff the capsule leaves the edge under gravity.
- After 30 stationary supported ticks a body sleeps. The tick still checks nearby support and obstruction. Velocity input, lost support or penetration can wake it. To remove a platform in a simulation, despawn its key between ticks.

## Standing at a step edge

Use `body.is_supported()` for the controller and `body.tread()` for the supporting solid number. Zero is valid. The rounded foot can touch a tread edge with a nearly horizontal normal. In that case physical ground can be absent while walking support persists. Conversely a narrow rail over empty space can produce a physical ground contact without walking support.

On an exposed platform the foot can rest on a walkable top even if the centre is past the rim. The default overhang is the radius divided by √2, about 22.6 cm for the default 32 cm radius. At that distance the round foot meets the edge at 45°, the usual slope limit. A stricter slope setting still applies. The same distance applies diagonally at a corner. The top must span at least 5 cm in both directions, scaled down for small feet. A rail narrower than that can block a fall without allowing sleep or a jump.

Following the same rim needs no floor below it. To snap down to a lower tread the solver measures the drop from the original surface, even if the bottom of the foot has already dipped below it. A second rim needs evidence of a real step. Leaving support starts the controller’s usual jump grace period.

A new steep transfer needs a supported approach, real swept clearance and a walkable face at the edge. The solver checks a continuous patch on each side of the contact, up to 5 cm deep and 8 cm across, scaled down for small feet. Both patches must fit the step height and at least one must be near the lip. A thin kerb can share a patch with adjacent paving. Boxes can split a patch along either axis. Complicated seams can be refused conservatively. Authored stair labels are unnecessary. For a fragmented strip the solver collects intersecting intervals once from each index, sorts them and scans once, taking O(n log n) time and O(n) temporary space for n intervals after the spatial queries.

The current position and integer state identify a transfer. Each tick rechecks the surfaces from current geometry, even at rest and on a server copy. No motion is required to keep support. The same 30-tick rule permits sleep there. Upward launch releases support immediately. A controller reading the previous tick before a platform edit learns about the edit on the next movement pass.

## Sizing stairs

The ten-step tests cover rises of 0.10–0.30 m, treads of 0.20–0.50 m and radii of 0.25–0.40 m. All tested combinations work in both directions. Horizontal speed stays steady. Vertical motion can be choppy, rising nearly 0.25 m in one 16 ms tick at 6 m/s. Ground reports the actual contact normal only when walkable. In the 1,800 flight tests the worst total without this physical ground was 55 ticks over a flight. The longest streak was six ticks. Walking support held throughout.

For a flat place to stand on each tread, allow at least the foot radius in depth. On a shallower tread of depth D with foot radius R, the largest rise that lets the foot sit flat at the front edge without hitting the next solid riser is R − √(R² − D²). For example, a 0.30 m radius on a 0.25 m tread allows about 0.134 m of rise for flat footing. Higher steps can still be climbed by moving from edge to edge. The configured step height and clear space for the entire capsule still apply.

## Scope and cost

These bodies collide independently with static boxes of infinite mass. They do not push each other, generate spin or interact with the separate grain and chain solvers. Boxes carry their own centre. Changing a box between ticks replaces its geometry instantly. A future kinematic platform would need the start and end transforms, a swept bound, relative movement at contact and transport of riders by the support key.

The tree indexes world bounds of boxes. A tick checks the current column identities per layout. It rebuilds a tree after edits, restores or replacement of copies. A level with no active body layouts needs no tree. An empty spatial query reaches no box distance tests. Arbitrary extra components on bodies and boxes are fine.

For each sweep, work in box coordinates. Between consecutive face crossings along the capsule spine, squared distance to the box is quadratic. Minimize each interval and subtract the radius. When the spine intersects the box, use the shallowest separating plane of the box extended along the spine. Sweeping advances only as far as a supporting plane allows. The rounded contact at a flush join becomes tangent to travel. A touching plane that the body moves along or away from cannot block it. Each slide tests the remaining path again.

Calculations use whole numbers: places in 2^24ths of a unit, directions and moments in 2^60ths ([same-bits.md](same-bits.md)). The result is rounded to integer positions and velocities. `normal` is in billionths (`level::NORMAL`). Ground tolerates one position unit of rounding. A sweep has 48 advances and a tick has 12 slide attempts. At the cap the solver may stop short. Avoid spawning bodies wedged between surfaces with insufficient room. There may be no valid recovery.

## Replay and servers

Send the same authored integer components to each server. All motion state, including the stair transition and rest count, is in the snapshot. Keep a box on one owner and give the others its read-only record via `Simulation::set_ghosts`. A simple small level sends all static boxes once per server and refreshes them after changes or restore. Replacing ghosts replaces the entire copy set. A streaming server must cover every swept query, including recovery, sliding, step clearance, downhill snap and the support patches. Include the full swept capsule and up to 5 cm along either side of a contact, 4 cm to either side across it, one step down and one rounding unit of margin. Include the whole capsule around the end of a snap as well. There is no chain of moving neighbours in this system. Send the ordinary entity record when transferring a player.

## References

[PhysX capsule and box contacts](https://github.com/NVIDIAGameWorks/PhysX/blob/4.1/physx/source/geomutils/src/contact/GuContactCapsuleBox.cpp) distinguish segment distance from penetration. [Box2D collision](https://box2d.org/documentation/md_collision.html) explains spurious internal edge normals. [Rapier character controllers](https://rapier.rs/docs/user_guides/rust/character_controller/) cover step clearance and ground snapping. [Godot CharacterBody3D](https://docs.godotengine.org/en/stable/classes/class_characterbody3d.html) describes slope limits, floor normals and stopping on slopes.

See [walking over steps](walking.md) for the client camera, default figure and headless comparisons.

[Unreal’s valid perch radius](https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Engine/UCharacterMovementComponent/GetValidPerchRadius) describes the usable radius on walkable edges. [Unity Character Controller grounding](https://docs.unity.cn/Packages/com.unity.charactercontroller%401.2/manual/concepts-grounding.html) distinguishes stable hits from ground snapping. Latch derives its default from the capsule geometry and exposes no extra setting.
