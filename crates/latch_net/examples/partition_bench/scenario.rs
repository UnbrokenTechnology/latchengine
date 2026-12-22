//! One crowd, watched by every setup at the same time.

use crate::crowd::{spawn, Body, Plan, AFTER, GO, STAY};
use crate::tally::{Copies, Field, Setup, Tally, Tick};
use crate::tiles::{Bin, Tiles};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Spread,
    Gathering,
    Stay,
    Leaving,
    After,
}

/// When what happened, in ticks.
#[derive(Clone, Copy, Debug, Default)]
pub struct Times {
    /// 95% of those who go are in the crowd.
    pub formed: u64,
    pub leave: u64,
    /// 95% of them are home again.
    pub gone: u64,
    pub end: u64,
}

pub struct Scenario {
    pub plan: Plan,
    pub bodies: Vec<Body>,
    bins: Vec<Vec<Bin>>,
    pub fields: Vec<Field>,
    pub tallies: Vec<Tally>,
    pub tick: u64,
    pub phase: Phase,
    pub times: Times,
    joining: u64,
}

/// What every setup did in one tick; copies only if asked for.
pub type Watched = Vec<(Tick, Option<Copies>)>;

/// Bodies that changed bin: from, to.
type Moves = Vec<(Bin, Bin)>;

const CHUNK: usize = 8_192;

impl Scenario {
    pub fn new(count: u64, seed: u64, tiles: &[Tiles], setups: &[Setup], budget: u64) -> Self {
        let (plan, bodies) = spawn(count, seed);
        let bins: Vec<Vec<Bin>> = tiles
            .iter()
            .map(|t| bodies.par_iter().map(|b| t.bin(b.at)).collect())
            .collect();
        let fields: Vec<Field> = tiles
            .iter()
            .zip(&bins)
            .map(|(t, bins)| Field::new(*t, bins.iter().copied()))
            .collect();
        let tallies = setups
            .iter()
            .map(|&s| Tally::new(s, &fields[s.field], budget))
            .collect();
        let joining = bodies.iter().filter(|b| b.slot.is_some()).count() as u64;
        Self {
            plan,
            bodies,
            bins,
            fields,
            tallies,
            tick: 0,
            phase: Phase::Spread,
            times: Times::default(),
            joining,
        }
    }

    pub fn done(&self) -> bool {
        self.phase == Phase::After && self.tick >= self.times.end
    }

    /// One tick: servers move cells, bodies move, everything is counted.
    pub fn step(&mut self, copies: bool) -> Watched {
        let (tick, plan) = (self.tick, self.plan);
        let tiles: Vec<Tiles> = self.fields.iter().map(|f| f.tiles).collect();
        // All bodies, and per cell size the bins of a chunk.
        let mut columns: Vec<_> = self.bins.iter_mut().map(|b| b.chunks_mut(CHUNK)).collect();
        let chunks: Vec<_> = self
            .bodies
            .chunks_mut(CHUNK)
            .map(|bodies| {
                (
                    bodies,
                    columns
                        .iter_mut()
                        .map(|c| c.next().expect("as long"))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let phase = self.phase;
        let parts: Vec<(u64, Vec<Moves>)> = chunks
            .into_par_iter()
            .map(|(bodies, mut bins)| {
                let mut there = 0;
                let mut moves = vec![Vec::new(); tiles.len()];
                for (i, body) in bodies.iter_mut().enumerate() {
                    body.at = plan.step(tick, body);
                    if body.slot.is_some() {
                        there += u64::from(match phase {
                            Phase::Gathering => plan.in_crowd(body.at),
                            Phase::Leaving => Plan::is_home(body),
                            _ => false,
                        });
                    }
                    for ((tiles, bins), moves) in tiles.iter().zip(&mut bins).zip(&mut moves) {
                        let bin = tiles.bin(body.at);
                        if bin != bins[i] {
                            moves.push((bins[i], bin));
                            bins[i] = bin;
                        }
                    }
                }
                (there, moves)
            })
            .collect();
        let mut there = 0;
        let mut moves = vec![Vec::new(); tiles.len()];
        for (arrived, part) in parts {
            there += arrived;
            for (all, part) in moves.iter_mut().zip(part) {
                all.extend(part);
            }
        }

        let paused = matches!(phase, Phase::Gathering | Phase::Leaving);
        let fields = &self.fields;
        let counts: Vec<Tick> = self
            .tallies
            .par_iter_mut()
            .map(|t| t.balance(tick, &fields[t.setup.field], paused))
            .collect();
        for (field, moves) in self.fields.iter_mut().zip(&moves) {
            field.apply(moves);
        }
        let fields = &self.fields;
        let watched = self
            .tallies
            .par_iter_mut()
            .zip(counts)
            .with_max_len(1)
            .map(|(tally, count)| {
                let field = &fields[tally.setup.field];
                let count = tally.count(field, &moves[tally.setup.field], count);
                (count, copies.then(|| tally.copies(field)))
            })
            .collect();

        self.tick += 1;
        self.turn(there);
        watched
    }

    fn turn(&mut self, there: u64) {
        let most = there * 100 >= self.joining * 95;
        let tick = self.tick;
        self.phase = match self.phase {
            Phase::Spread if tick >= GO => Phase::Gathering,
            Phase::Gathering if most => {
                self.times.formed = tick;
                self.times.leave = tick + STAY;
                self.plan.leave = tick + STAY;
                Phase::Stay
            }
            Phase::Stay if tick >= self.times.leave => Phase::Leaving,
            Phase::Leaving if most => {
                self.times.gone = tick;
                self.times.end = tick + AFTER;
                Phase::After
            }
            same => same,
        };
    }
}
