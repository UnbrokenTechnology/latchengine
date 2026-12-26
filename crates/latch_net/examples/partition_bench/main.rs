//! How to spread the world over servers: ranges along a Hilbert curve that
//! are balanced all the time, or a hash ring (#27).
//!
//! ```sh
//! cargo run --release -p latch_net --example partition_bench -- \
//!     run [bodies=10000,100000,1000000] [servers=4,16,64] [seeds=1,2,3] \
//!         [cells=192,48,24] [masses=equal|mixed] [budget=5] [series=16]
//! cargo run --release -p latch_net --example partition_bench -- \
//!     check [bodies=] [servers=] [seeds=] [cells=] [masses=] [from=TICK] [ticks=300]
//! ```
//!
//! `run`: four fifths of the bodies of a world of 3 x 3 km meet in one place,
//! stay 48 s and go home. Every setup watches the same crowd. Prints a `row`
//! line of CSV per setup and seed, and a table of medians per size. With
//! `series=N` also a `series` line every 100 ticks for N servers, first seed.
//!
//! `check`: the same crowd in real `Game`s joined by the real
//! `BorderExchange`; panics unless it owns, hands over and copies exactly
//! what `run` counts.
//!
//! What is the engine's: cells (`CellGrid`), the copy margin
//! (`RegionResolver::copy_distance`), random numbers, and in `check` the
//! exchange. What is a model: both rules (`owners.rs`) and the crowd, whose
//! bodies do not collide.

mod check;
mod crowd;
mod owners;
mod scenario;
mod summary;
mod tally;
mod tiles;

use check::Case;
use latch_core::collision::{BoxWalls, RegionResolver, ResolverConfig, SleepParams, SphereParams};
use latch_core::Fraction;
use owners::Rule;
use scenario::{Scenario, Times};
use std::time::Instant;
use summary::Watch;
use tally::Setup;
use tiles::Tiles;

/// Copies are counted every so many ticks; everything else in every tick.
const SAMPLE: u64 = 32;
/// Width of a body.
const WIDTH: i32 = 80_000;

/// How far a server must see past its cells for bodies that collide, by the
/// engine's own rule.
fn margin(mixed: bool) -> i32 {
    let params = SphereParams {
        diameter: WIDTH,
        walls: BoxWalls {
            min: [i32::MIN; 3],
            max: [i32::MAX; 3],
        },
        gravity: [0; 3],
        contact_margin: 2_000,
        linear_damping: Fraction::ALL,
        tangent_friction: Fraction::NONE,
        sleep: SleepParams::for_diameter(WIDTH),
    };
    let config = ResolverConfig {
        order_free: true,
        ..ResolverConfig::default()
    };
    let resolver = RegionResolver::new(params, config);
    let (widest, fastest) = (WIDTH as u32, crowd::FASTEST as u32);
    let distance = if mixed {
        resolver.copy_distance(widest, fastest)
    } else {
        resolver.copy_distance_for_equal_masses(widest, fastest)
    };
    i32::try_from(distance).expect("a margin inside the world")
}

struct Options(Vec<(String, String)>);
impl Options {
    fn text(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    fn list(&self, name: &str, or: &[u64]) -> Vec<u64> {
        let parse = |v: &str| v.parse().unwrap_or_else(|_| panic!("{name}={v}"));
        self.text(name)
            .map_or(or.to_vec(), |text| text.split(',').map(parse).collect())
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "run".into());
    let options = Options(
        args.map(|a| {
            a.split_once('=')
                .map(|(n, v)| (n.into(), v.into()))
                .expect("name=value")
        })
        .collect(),
    );
    let margin = margin(options.text("masses") == Some("mixed"));
    let budget = options.list("budget", &[tally::DEFAULT_BUDGET])[0];
    let seeds = options.list("seeds", &[1, 2, 3]);
    let servers: Vec<usize> = options
        .list("servers", &[4, 16, 64])
        .into_iter()
        .map(|s| s as usize)
        .collect();
    let meters: Vec<i32> = options
        .list("cells", &[192, 48, 24])
        .into_iter()
        .map(|c| c as i32)
        .collect();
    let tiles: Vec<Tiles> = meters.iter().map(|&m| Tiles::new(m, margin)).collect();
    println!(
        "margin {:.2} m, budget {budget}%",
        f64::from(margin) / f64::from(crowd::METER)
    );
    match mode.as_str() {
        "run" => {
            let series = options.list("series", &[0])[0] as usize;
            for bodies in options.list("bodies", &[10_000, 100_000, 1_000_000]) {
                run(bodies, &seeds, &servers, &tiles, budget, series);
            }
        }
        "check" => {
            let from = options.text("from").map(|t| t.parse().expect("a tick"));
            let ticks = options.list("ticks", &[300])[0];
            for bodies in options.list("bodies", &[10_000]) {
                for (&seed, &servers) in seeds
                    .iter()
                    .flat_map(|s| servers.iter().map(move |n| (s, n)))
                {
                    for (&tiles, rule) in tiles.iter().flat_map(|t| Rule::ALL.map(|r| (t, r))) {
                        let setup = Setup {
                            rule,
                            servers,
                            field: 0,
                            late: false,
                        };
                        let case = Case {
                            count: bodies,
                            seed,
                            tiles,
                            margin,
                            from,
                            ticks,
                            budget,
                        };
                        check::check(case, setup);
                    }
                }
            }
        }
        other => panic!("run or check, not {other}"),
    }
}

fn run(bodies: u64, seeds: &[u64], servers: &[usize], tiles: &[Tiles], budget: u64, series: usize) {
    let setups = tally::setups(servers, tiles.len());
    let meters: Vec<i32> = tiles.iter().map(|t| t.meters).collect();
    let mut rows = vec![Vec::new(); setups.len()];
    println!(
        "columns,bodies,seed,cell,servers,rule,{}",
        summary::COLUMNS.join(",")
    );
    for &seed in seeds {
        let start = Instant::now();
        let mut scenario = Scenario::new(bodies, seed, tiles, &setups, budget);
        let mut watches: Vec<Watch> = setups.iter().map(|_| Watch::default()).collect();
        while !scenario.done() {
            let (tick, phase) = (scenario.tick, scenario.phase);
            let line = tick % 100 == 0 && series > 0 && seed == seeds[0];
            let seen = scenario.step(tick % SAMPLE == 0 || line);
            for ((watch, setup), seen) in watches.iter_mut().zip(&setups).zip(seen) {
                // The mean of the copies is over evenly spaced ticks.
                let counted = (seen.0, seen.1.filter(|_| tick % SAMPLE == 0));
                watch.add(
                    tick,
                    phase,
                    scenario.times,
                    bodies,
                    setup.servers as u64,
                    counted,
                );
                if let (true, Some(copies)) = (line && setup.servers == series, seen.1) {
                    let (meters, name) = (meters[setup.field], summary::label(setup));
                    println!(
                        "series,{bodies},{meters},{series},{name},{tick},{phase:?},{},{},{},{}",
                        seen.0.heaviest, seen.0.lightest, seen.0.handed, copies.held
                    );
                }
            }
        }
        for ((setup, watch), rows) in setups.iter().zip(&watches).zip(&mut rows) {
            let row = watch.row(bodies, setup.servers as u64);
            let text: Vec<String> = row.iter().map(|v| format!("{v:.3}")).collect();
            let (meters, name) = (meters[setup.field], summary::label(setup));
            println!(
                "row,{bodies},{seed},{meters},{},{name},{}",
                setup.servers,
                text.join(",")
            );
            rows.push(row);
        }
        let Times {
            formed,
            leave,
            gone,
            end,
        } = scenario.times;
        println!(
            "times,{bodies},{seed},crowd radius {} m, formed {formed}, left {leave}, home {gone}, end {end}, took {:.0} s",
            scenario.plan.radius / i64::from(crowd::METER),
            start.elapsed().as_secs_f64()
        );
    }
    println!(
        "\n{bodies} bodies, medians of {} seeds (lowest-highest)\n",
        seeds.len()
    );
    summary::table(&setups, &meters, &rows);
    println!();
}
