//! Builds a map's [`GroundLayout`] off the main thread as soon as match
//! setup picks the map, so the match's first frame need not, and keeps the
//! latest one for a rematch on the same map.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use aftermine_sim::Scenario;
use aftermine_sim::map::Map;

use super::GroundLayout;

/// Everything [`GroundLayout::build`] reads from a scenario.
#[derive(PartialEq)]
struct Key {
    map: Vec<String>,
    levels: Vec<String>,
    players: usize,
    mode: aftermine_sim::scenario::ScenarioMode,
}

impl Key {
    fn of(scenario: &Scenario) -> Self {
        Self {
            map: scenario.map.clone(),
            levels: scenario.levels.clone(),
            players: scenario.players.len(),
            mode: scenario.mode,
        }
    }
}

enum Slot {
    Building(JoinHandle<Option<GroundLayout>>),
    Built(Option<Arc<GroundLayout>>),
}

#[derive(Default)]
struct Prefetcher {
    latest: Option<(Key, Slot)>,
}

impl Prefetcher {
    fn prefetch(&mut self, scenario: &Scenario) {
        let key = Key::of(scenario);
        if self
            .latest
            .as_ref()
            .is_some_and(|(latest, _)| *latest == key)
        {
            return;
        }
        let scenario = scenario.clone();
        let spawned = std::thread::Builder::new()
            .name("ground-layout".into())
            .spawn(move || {
                let (map, _) = Map::parse_tiered(&scenario.map, &scenario.levels).ok()?;
                Some(GroundLayout::build(&map, &scenario))
            });
        // Without a thread, the first draw builds the layout itself.
        self.latest = spawned.ok().map(|handle| (key, Slot::Building(handle)));
    }

    fn take(&mut self, scenario: &Scenario) -> Option<Arc<GroundLayout>> {
        let (key, slot) = self.latest.as_mut()?;
        if *key != Key::of(scenario) {
            return None;
        }
        if let Slot::Building(_) = slot
            && let Slot::Building(handle) = std::mem::replace(slot, Slot::Built(None))
        {
            *slot = Slot::Built(handle.join().ok().flatten().map(Arc::new));
        }
        match slot {
            Slot::Built(layout) => layout.clone(),
            Slot::Building(_) => None,
        }
    }
}

static LATEST: Mutex<Prefetcher> = Mutex::new(Prefetcher { latest: None });

/// Starts building `scenario`'s ground layout on a background thread,
/// unless the latest one is already for the same map.
pub(crate) fn prefetch(scenario: &Scenario) {
    LATEST
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .prefetch(scenario);
}

/// The prefetched layout for `scenario`'s map, waiting for it if it is
/// still being built; `None` when none was started for this map.
pub(crate) fn take(scenario: &Scenario) -> Option<Arc<GroundLayout>> {
    LATEST
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(scenario)
}

#[cfg(test)]
mod tests;
