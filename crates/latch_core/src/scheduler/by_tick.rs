//! Values by tick, for the short stretch of ticks around the present.

use super::TickInputs;
use std::collections::VecDeque;

/// One value per tick, ascending. Meant for a window that moves along: new
/// ticks come in at the end and old ones leave at the front, in memory that
/// is asked for once.
#[derive(Debug, PartialEq, Eq)]
pub struct ByTick<T>(VecDeque<(u64, T)>);

impl<T> Default for ByTick<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T: Clone> Clone for ByTick<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
    fn clone_from(&mut self, other: &Self) {
        self.0.clone_from(&other.0);
    }
}

impl<T> ByTick<T> {
    fn find(&self, tick: u64) -> Result<usize, usize> {
        match self.0.back() {
            Some(&(last, _)) if last < tick => Err(self.0.len()),
            _ => self.0.binary_search_by_key(&tick, |(at, _)| *at),
        }
    }

    pub fn get(&self, tick: u64) -> Option<&T> {
        self.find(tick).ok().map(|at| &self.0[at].1)
    }

    /// Set the value of `tick` and return the one it had.
    pub fn insert(&mut self, tick: u64, value: T) -> Option<T> {
        match self.find(tick) {
            Ok(at) => Some(std::mem::replace(&mut self.0[at].1, value)),
            Err(at) => {
                self.0.insert(at, (tick, value));
                None
            }
        }
    }

    /// The value of `tick`, from `new` if it has none yet.
    pub fn or_insert_with(&mut self, tick: u64, new: impl FnOnce() -> T) -> &mut T {
        let at = self.find(tick).unwrap_or_else(|at| {
            self.0.insert(at, (tick, new()));
            at
        });
        &mut self.0[at].1
    }

    /// Take out the oldest value if it is of a tick before `tick`.
    pub fn pop_before(&mut self, tick: u64) -> Option<T> {
        let old = self.first_tick().is_some_and(|first| first < tick);
        old.then(|| self.0.pop_front()).flatten().map(|(_, v)| v)
    }

    /// Hold nothing, and keep the memory.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn first_tick(&self) -> Option<u64> {
        self.0.front().map(|&(tick, _)| tick)
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, &T)> {
        self.0.iter().map(|(tick, value)| (*tick, value))
    }
}

/// The inputs of several ticks. What was dropped or cleared leaves its
/// memory for later ticks.
#[derive(Clone, Debug, Default)]
pub struct InputLog {
    ticks: ByTick<TickInputs>,
    /// Empty.
    spare: Vec<TickInputs>,
}

impl PartialEq for InputLog {
    fn eq(&self, other: &Self) -> bool {
        self.ticks == other.ticks
    }
}
impl Eq for InputLog {}

impl InputLog {
    pub fn get(&self, tick: u64) -> Option<&TickInputs> {
        self.ticks.get(tick)
    }

    /// The inputs of `tick`, to add to.
    pub fn at(&mut self, tick: u64) -> &mut TickInputs {
        let spare = &mut self.spare;
        self.ticks
            .or_insert_with(tick, || spare.pop().unwrap_or_default())
    }

    /// Forget every tick before `tick`. Returns how many inputs they had.
    pub fn drop_before(&mut self, tick: u64) -> usize {
        let mut dropped = 0;
        while let Some(mut inputs) = self.ticks.pop_before(tick) {
            dropped += inputs.len();
            inputs.clear();
            self.spare.push(inputs);
        }
        dropped
    }

    pub fn clear(&mut self) {
        while let Some((_, mut inputs)) = self.ticks.0.pop_front() {
            inputs.clear();
            self.spare.push(inputs);
        }
    }

    /// Add every input of `later`, as [`TickInputs::merge`] tick by tick.
    pub fn merge(&mut self, later: &InputLog) {
        for (tick, inputs) in later.iter() {
            self.at(tick).merge(inputs);
        }
    }

    pub fn first_tick(&self) -> Option<u64> {
        self.ticks.first_tick()
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, &TickInputs)> {
        self.ticks.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_stay_in_order_whenever_they_come() {
        let mut values = ByTick::default();
        for tick in [5, 7, 6, 2, 9, 2] {
            values.insert(tick, tick * 10);
        }
        assert_eq!(values.insert(7, 1), Some(70));
        assert!(values.iter().map(|(t, _)| t).eq([2, 5, 6, 7, 9]));
        assert_eq!((values.get(6), values.get(8)), (Some(&60), None));
        assert_eq!(*values.or_insert_with(8, || 3), 3);
        assert_eq!(values.pop_before(3), Some(20));
        assert_eq!(values.pop_before(5), None);
        assert_eq!(values.first_tick(), Some(5));
    }
}
