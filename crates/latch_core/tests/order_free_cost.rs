//! Timing the same 20,000-body mixture in motion and after settling.
mod common;
use common::mixed_scene::*;
use latch_core::collision::{SleepParams, SphereParams};
use std::time::Instant;

fn time(run: &mut MixedRun) {
    let mut samples = Vec::new();
    for _ in 0..50 {
        let start = Instant::now();
        run.tick();
        samples.push(start.elapsed().as_secs_f64() * 1000.);
    }
    samples.sort_by(f64::total_cmp);
    println!("COST {:.3} awake {}", samples[25], run.stats.grains - run.stats.asleep);
}

#[test]
#[ignore = "measurement"]
fn mixed_cost() {
    let mut scene = mixed_pile(20000, [-60000, 0, -60000], [60000, 60000], 1);
    let params = boxed(60000, 60000);
    let mut config = order_free(10);
    if let Ok(reach) = std::env::var("REACH") {
        config.impact_reach = reach.parse().unwrap();
    }
    // `ACCOUNT=off`: without impact records.
    if std::env::var("ACCOUNT").as_deref() == Ok("off") {
        config.impact_holds = false;
    }
    let mut run = MixedRun::new(
        scene.clone(),
        SphereParams {
            sleep: SleepParams::OFF,
            ..params
        },
        config,
    );
    run.ticks(150);
    time(&mut run);
    if std::env::var_os("SETTLE").is_some() {
        // Keep a few independent falling bodies above the pile to exercise
        // neighbour search even when the entire bed has fallen asleep.
        for b in scene.balls.iter_mut().take(20) {
            b.pos[1] += 100_000_000;
        }
        let mut bed = MixedRun::new(scene, params, config);
        bed.ticks(1500);
        time(&mut bed);
    }
}
