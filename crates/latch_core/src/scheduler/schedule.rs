//! Systems in order, grouped into stages that can run in parallel.

use super::compiled_system::CompiledSystem;
use super::system::SystemCode;
use super::{DeclaredStream, Key, ScheduleError, System};
use crate::ecs::query::{Limits, QueryViews, WorldLimits};
use crate::ecs::{Component, ComponentId};

/// Systems that run together: none writes a component another one in the
/// stage reads or writes, and all read the state as of the stage's start.
pub(crate) struct Stage {
    /// World systems, run one after another before the row systems.
    pub world_systems: Vec<usize>,
    /// Row systems, whose tiles run in parallel.
    pub row_systems: Vec<usize>,
}

/// An ordered list of systems, checked and grouped into stages.
///
/// The result of a tick is the same as running the systems one after
/// another in the order given, each reading what the earlier ones wrote.
/// The schedule finds which systems do not depend on each other and runs
/// them in the same stage, in parallel:
///
/// * a system that reads or writes a component an earlier system writes
///   goes to a later stage than that system;
/// * a system that writes a component an earlier system reads goes to that
///   stage or later (in one stage, reads see the stage's start: the
///   double buffer keeps the old value until the stage ends);
/// * otherwise it joins the earliest stage allowed.
///
/// So a component has one writer per stage, and the result depends only on
/// the order of systems, never on threads or timing.
pub struct Schedule {
    pub(crate) systems: Vec<CompiledSystem>,
    pub(crate) stages: Vec<Stage>,
    pub(crate) views: QueryViews,
}

impl Schedule {
    /// With the [standard](QueryViews::standard) query views.
    pub fn build(systems: Vec<System>) -> Result<Self, ScheduleError> {
        Self::build_with_views(systems, QueryViews::standard())
    }

    /// With the query views that `views` registers.
    pub fn build_with_views(
        systems: Vec<System>,
        mut views: QueryViews,
    ) -> Result<Self, ScheduleError> {
        let mut compiled: Vec<CompiledSystem> = Vec::with_capacity(systems.len());
        let mut stage_of: Vec<usize> = Vec::with_capacity(systems.len());
        for system in systems {
            let system = compile(system, &mut views)?;
            if compiled.iter().any(|s| s.name == system.name) {
                return Err(ScheduleError::DuplicateName { name: system.name });
            }
            check_streams(&compiled, &system)?;
            let mut stage = 0;
            for (earlier, &earlier_stage) in compiled.iter().zip(&stage_of) {
                if let Some(&component) = earlier.writes.iter().find(|c| system.lookups.contains(c))
                {
                    return Err(ScheduleError::LookupAfterWrite {
                        system: system.name,
                        component,
                        writer: earlier.name.clone(),
                    });
                }
                if overlaps(&earlier.writes, &system.filter) {
                    stage = stage.max(earlier_stage + 1);
                }
                if overlaps(&earlier.reads, &system.writes)
                    || overlaps(&earlier.lookups, &system.writes)
                {
                    stage = stage.max(earlier_stage);
                }
            }
            stage_of.push(stage);
            compiled.push(system);
        }

        let count = stage_of.iter().map(|s| s + 1).max().unwrap_or(0);
        let mut stages: Vec<Stage> = (0..count)
            .map(|_| Stage {
                world_systems: Vec::new(),
                row_systems: Vec::new(),
            })
            .collect();
        for (index, (system, &stage)) in compiled.iter().zip(&stage_of).enumerate() {
            match system.code {
                SystemCode::World(_) => stages[stage].world_systems.push(index),
                SystemCode::Rows(_) => stages[stage].row_systems.push(index),
            }
        }
        Ok(Self {
            systems: compiled,
            stages,
            views,
        })
    }

    /// State how far the systems of this game look and how wide its bodies
    /// are ([`define_world_limits!`](crate::define_world_limits)). Without
    /// it they are the [standard](crate::ecs::query::StandardLimits) ones.
    ///
    /// A wider body cannot be spawned, and a server that gets too few
    /// copies of its neighbors' entities refuses to start.
    pub fn with_limits<L: WorldLimits>(mut self) -> Self {
        self.views.stated = Some(Limits::of::<L>());
        self
    }

    /// Number of stages (parallel groups) per tick.
    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    /// Names of the systems in each stage, in order.
    pub fn stages(&self) -> Vec<Vec<&str>> {
        self.stages
            .iter()
            .map(|stage| {
                let mut names: Vec<usize> = stage
                    .world_systems
                    .iter()
                    .chain(&stage.row_systems)
                    .copied()
                    .collect();
                names.sort_unstable();
                names
                    .into_iter()
                    .map(|i| self.systems[i].name.as_str())
                    .collect()
            })
            .collect()
    }
}

fn compile(system: System, views: &mut QueryViews) -> Result<CompiledSystem, ScheduleError> {
    let System {
        name,
        reads,
        writes,
        mut lookups,
        queries,
        streams,
        code,
    } = system;
    let code = code.ok_or_else(|| ScheduleError::NoCode { name: name.clone() })?;
    let writes = sorted(writes);
    let reads: Vec<ComponentId> = sorted(reads)
        .into_iter()
        .filter(|c| !writes.contains(c))
        .collect();
    // A view reads other entities, so it is a lookup of all it is built from.
    for &(id, view) in &queries {
        let Some(reads) = views.use_view(id) else {
            return Err(ScheduleError::UnknownView {
                system: name,
                view,
                component: id.component,
            });
        };
        lookups.extend_from_slice(reads);
    }
    let lookups = sorted(lookups);
    if reads.is_empty() && writes.is_empty() {
        return Err(ScheduleError::EmptyAccess { name });
    }
    if writes.contains(&Key::id()) {
        return Err(ScheduleError::WritesKey { name });
    }
    if writes.len() > 64 {
        return Err(ScheduleError::TooManyWrites {
            name,
            count: writes.len(),
        });
    }
    let filter = sorted(reads.iter().chain(&writes).copied().collect());
    Ok(CompiledSystem {
        name,
        reads,
        writes,
        lookups,
        queries: queries.into_iter().map(|(id, _)| id).collect(),
        streams,
        filter,
        code,
    })
}

/// Two streams with one number, or one stream in two systems, would roll
/// the same numbers for the same entity.
fn check_streams(earlier: &[CompiledSystem], system: &CompiledSystem) -> Result<(), ScheduleError> {
    let same_number = |a: &DeclaredStream, b: &DeclaredStream| {
        if a.id == b.id && a.rust_type != b.rust_type {
            return Err(ScheduleError::StreamNumberTaken {
                id: a.id,
                first: a.name,
                second: b.name,
            });
        }
        Ok(())
    };
    for (i, stream) in system.streams.iter().enumerate() {
        for before in &system.streams[..i] {
            same_number(before, stream)?;
        }
        for other in earlier {
            for before in &other.streams {
                same_number(before, stream)?;
                if before.rust_type == stream.rust_type {
                    return Err(ScheduleError::StreamShared {
                        stream: stream.name,
                        first: other.name.clone(),
                        second: system.name.clone(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn sorted(mut ids: Vec<ComponentId>) -> Vec<ComponentId> {
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn overlaps(a: &[ComponentId], b: &[ComponentId]) -> bool {
    a.iter().any(|c| b.contains(c))
}
