use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

use time::OffsetDateTime;
use tokio::time::Instant;

use crate::{ContainerState, Loop};

const WINDOW: Duration = Duration::from_mins(10);
const EXITS: usize = 3;
/// Docker waits at most 1 minute between restarts, so a looping container is always restarting or
/// younger than this.
const YOUNG: Duration = Duration::from_mins(2);
/// A `kill` that is not followed by an exit in this time was a signal such as "reload".
const KILL_VALID: Duration = Duration::from_mins(1);

/// Counts exits nobody asked for, from Docker's events.
#[derive(Debug)]
pub(crate) struct LoopTracker {
    watching_since: Instant,
    exits: HashMap<String, VecDeque<Instant>>,
    killed: HashMap<String, Instant>,
}

impl LoopTracker {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            watching_since: now,
            exits: HashMap::new(),
            killed: HashMap::new(),
        }
    }

    /// Events were missed, so the time watched starts again. Exits already seen still count.
    pub(crate) fn reconnected(&mut self, now: Instant) {
        self.watching_since = now;
        self.killed.clear();
    }

    pub(crate) fn record(&mut self, id: &str, action: &str, now: Instant) {
        match action {
            "kill" => {
                self.killed.insert(id.to_owned(), now);
            }
            "die" => {
                let planned = self
                    .killed
                    .remove(id)
                    .is_some_and(|at| now - at < KILL_VALID);
                if !planned {
                    let exits = self.exits.entry(id.to_owned()).or_default();
                    exits.push_back(now);
                    if exits.len() > EXITS {
                        exits.pop_front();
                    }
                }
            }
            "destroy" => {
                self.exits.remove(id);
                self.killed.remove(id);
            }
            _ => {}
        }
    }

    pub(crate) fn check(&self, id: &str, facts: &LoopFacts, now: Instant) -> Loop {
        let exits = self.exits.get(id).map_or(0, |exits| {
            exits.iter().filter(|at| now - **at < WINDOW).count()
        });
        if facts.state == ContainerState::Running && exits >= EXITS {
            return Loop::Yes;
        }
        if now - self.watching_since >= WINDOW && facts.state == ContainerState::Running {
            return Loop::No;
        }
        facts.check_once()
    }
}

/// What a single read tells about a container.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LoopFacts {
    pub(crate) state: ContainerState,
    pub(crate) restarts: i64,
    pub(crate) started_at: Option<OffsetDateTime>,
    pub(crate) now: OffsetDateTime,
}

impl LoopFacts {
    /// The best answer without having watched. The restart count never resets, so on its own it
    /// says nothing about now.
    pub(crate) fn check_once(&self) -> Loop {
        let young = self.started_at.is_some_and(|at| self.now - at < YOUNG);
        match self.state {
            ContainerState::Restarting => Loop::Yes,
            ContainerState::Running if young && self.restarts >= 3 => Loop::Possible,
            _ => Loop::No,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_mins(1);

    fn facts(state: ContainerState, restarts: i64, age: Duration) -> LoopFacts {
        let now = OffsetDateTime::now_utc();
        LoopFacts {
            state,
            restarts,
            started_at: Some(now - age),
            now,
        }
    }

    #[test]
    fn a_single_read() {
        use ContainerState::{Exited, Restarting, Running};
        assert_eq!(facts(Restarting, 0, MINUTE).check_once(), Loop::Yes);
        assert_eq!(
            facts(Running, 6000, Duration::from_secs(1)).check_once(),
            Loop::Possible
        );
        assert_eq!(facts(Running, 6000, 3 * MINUTE).check_once(), Loop::No);
        assert_eq!(
            facts(Running, 1, Duration::from_secs(1)).check_once(),
            Loop::No
        );
        assert_eq!(
            facts(Exited, 6000, Duration::from_secs(1)).check_once(),
            Loop::No
        );
    }

    #[test]
    fn three_unplanned_exits_are_a_loop_until_they_are_old() {
        let start = Instant::now();
        let mut tracker = LoopTracker::new(start);
        let running = facts(ContainerState::Running, 0, MINUTE);
        for minute in 0..3 {
            assert_eq!(
                tracker.check("a", &running, start + minute * MINUTE),
                Loop::No
            );
            tracker.record("a", "die", start + minute * MINUTE);
        }
        assert_eq!(tracker.check("a", &running, start + 2 * MINUTE), Loop::Yes);
        assert_eq!(tracker.check("b", &running, start + 2 * MINUTE), Loop::No);
        // It gave up: stopped, not looping.
        let exited = facts(ContainerState::Exited, 3, MINUTE);
        assert_eq!(tracker.check("a", &exited, start + 2 * MINUTE), Loop::No);
        assert_eq!(tracker.check("a", &running, start + 13 * MINUTE), Loop::No);
    }

    #[test]
    fn asked_for_exits_do_not_count() {
        let start = Instant::now();
        let mut tracker = LoopTracker::new(start);
        for _ in 0..5 {
            tracker.record("a", "kill", start);
            tracker.record("a", "die", start);
        }
        assert_eq!(
            tracker.check("a", &facts(ContainerState::Running, 0, MINUTE), start),
            Loop::No
        );
        // A reload signal long ago does not excuse a later crash.
        for minute in [2, 4, 6] {
            tracker.record("a", "kill", start + minute * MINUTE);
            tracker.record("a", "die", start + (minute + 1) * MINUTE);
        }
        let running = facts(ContainerState::Running, 0, MINUTE);
        assert_eq!(tracker.check("a", &running, start + 7 * MINUTE), Loop::Yes);
    }

    #[test]
    fn possible_is_dropped_after_watching_long_enough() {
        let start = Instant::now();
        let mut tracker = LoopTracker::new(start);
        let suspicious = facts(ContainerState::Running, 9, Duration::from_secs(5));
        assert_eq!(tracker.check("a", &suspicious, start), Loop::Possible);
        assert_eq!(tracker.check("a", &suspicious, start + WINDOW), Loop::No);
        tracker.reconnected(start + WINDOW);
        assert_eq!(
            tracker.check("a", &suspicious, start + WINDOW),
            Loop::Possible
        );
    }
}
