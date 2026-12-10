//! Fitting a world saved under another sim's rules to today's stats.

use super::{
    Building, BuildingPhase, IdleFacing, Motor, PointDefense, Recovery, Rider, State, Unit,
    salvage_credit, valid_air_motion,
};
use crate::Tick;
use crate::stats::{self, UnitStats};
use chassis::fx::{Fx, Vec2Fx};
use core::num::NonZeroU8;
use std::collections::BTreeMap;

impl State {
    /// Brings each saved value that a check in [`State::validate_invariants`]
    /// bounds by a stat within today's stats, and recomputes each value a
    /// check derives exactly from one. A world saved under rules with a
    /// higher limit then passes the checks. What no adjustment can fit, such
    /// as a changed radius, footprint or ability, is left for them to refuse.
    pub(super) fn conform_to_stats(&mut self) {
        let tick = self.tick;
        let reserve = u16::try_from(stats::FOUNDRY_RECOVERY_RESERVE).unwrap_or(u16::MAX);
        for player in &mut self.players {
            if let Recovery::Active { target, allowance } = &mut player.recovery {
                *target = (*target).min(reserve);
                *allowance = (*allowance).min(*target);
            }
        }
        for unit in &mut self.units {
            conform_unit(unit, tick);
        }
        self.conform_drone_bays();
        for building in &mut self.buildings {
            conform_building(building);
        }
        self.conform_training_queues();
        for crash in &mut self.aircraft_crashes {
            if let Some((started, arrival)) =
                refit_flight(tick, crash.arrival, stats::RULES.aircraft_crash_ticks)
            {
                (crash.started, crash.arrival) = (started, arrival);
            }
            let reach = crash.kind.stats().speed * Fx::from_num(stats::RULES.aircraft_crash_ticks);
            let path = crash.impact - crash.launch;
            if path.length_sq() > reach * reach {
                let pulled = crash.launch + path * (reach / path.length());
                // Rounding can leave the pulled point a hair long; the
                // wreck then falls where it is.
                crash.impact = if crash.launch.dist_sq(pulled) <= reach * reach {
                    pulled
                } else {
                    crash.launch
                };
            }
        }
        self.aircraft_crashes
            .sort_by_key(|crash| (crash.started, crash.unit));
        for warhead in &mut self.warheads {
            let flight = stats::WARHEAD.flight_ticks(warhead.launch, warhead.impact);
            if let Some((launched_at, arrival)) = refit_flight(tick, warhead.arrival, flight) {
                (warhead.launched_at, warhead.arrival) = (launched_at, arrival);
            }
        }
        for vision in &mut self.vision {
            vision.conform_to_stats(tick);
        }
    }

    /// Cancels queued units past a lowered queue cap from the back, refunding
    /// each as a cancel would; the unit in training stays.
    fn conform_training_queues(&mut self) {
        for building in &mut self.buildings {
            while building.queue.len() > stats::RULES.queue_cap {
                let Some(kind) = building.queue.pop_back() else {
                    break;
                };
                if let Some(owner) = self.players.get_mut(usize::from(building.player.0)) {
                    owner.scrap = owner.scrap.saturating_add(kind.stats().cost);
                }
            }
        }
    }

    /// Keeps each bay's docked drones, then its ordered ones, within what it
    /// holds beside the drones already flying for it.
    fn conform_drone_bays(&mut self) {
        let mut flying: BTreeMap<_, usize> = BTreeMap::new();
        for host in self.units.iter().filter_map(|unit| unit.host) {
            *flying.entry(host).or_default() += 1;
        }
        for unit in &mut self.units {
            let (Some(bay), Some(limit)) = (&mut unit.bay, unit.kind.stats().bay) else {
                continue;
            };
            let room = usize::from(limit.capacity)
                .saturating_sub(flying.get(&unit.id).copied().unwrap_or_default());
            let room = u8::try_from(room).unwrap_or(u8::MAX);
            bay.docked = bay.docked.min(room);
            bay.ordered = bay.ordered.min(room - bay.docked);
            bay.progress = if bay.ordered == 0 {
                0
            } else {
                bay.progress.min(limit.build_ticks.saturating_sub(1))
            };
            bay.alert = bay.alert.min(stats::RULES.recall_ticks);
        }
    }
}

fn conform_unit(unit: &mut Unit, tick: Tick) {
    let stats = unit.kind.stats();
    unit.hp = unit.hp.min(stats.max_hp);
    conform_cooldowns(&mut unit.cooldowns, stats);
    if let Some(held) = &mut unit.point_defense {
        conform_point_defense(held, stats);
    }
    if let (Some(mounts), Some(guns)) = (&mut unit.mounts, stats.mounts) {
        for (slot, bearing) in mounts.bearings.iter_mut().enumerate() {
            match guns.mounts.get(slot) {
                Some(mount) if !mount.covers(*bearing) => {
                    *bearing = mount.arc_centre.cast_unsigned();
                }
                Some(_) => {}
                None => *bearing = 0,
            }
        }
        if let IdleFacing::Holding { ticks } = mounts.facing {
            mounts.facing = NonZeroU8::new(ticks.get().min(guns.facing_hold))
                .map_or(IdleFacing::Free, |ticks| IdleFacing::Holding { ticks });
        }
    }
    if let Some(worker) = &mut unit.worker {
        worker.carrying = worker
            .carrying
            .min(stats.harvest.map_or(0, |harvest| harvest.capacity));
        if let Some(release) = &mut worker.unloading {
            release.elapsed = release.elapsed.min(stats::RULES.unload_ticks - 1);
        }
        let retry = tick.saturating_add(stats::RULES.harvest_danger_retry_ticks);
        worker.danger_retry_at = worker.danger_retry_at.map(|at| at.min(retry));
    }
    match &mut unit.motor {
        Motor::Ground { speed, stall_ticks } => {
            *speed = (*speed).min(stats.speed);
            *stall_ticks = (*stall_ticks).min(stats::RULES.stall_replan_ticks - 1);
        }
        Motor::Braced { ticks, traverse } => {
            if let Some(brace) = stats.brace {
                if let Some(fitted) = NonZeroU8::new(ticks.get().min(brace.deploy_ticks)) {
                    *ticks = fitted;
                }
                let arc = brace.traverse.map_or(0, |traverse| traverse.arc);
                let arc = i8::try_from(arc).unwrap_or(i8::MAX);
                *traverse = (*traverse).clamp(-arc, arc);
            }
        }
        Motor::Airborne { .. } | Motor::Landed => {}
    }
    // An aircraft over its new top speed stops and accelerates again.
    if !valid_air_motion(unit)
        && let Motor::Airborne { motion } = &mut unit.motor
    {
        *motion = Vec2Fx::ZERO;
    }
    if let Some(leash) = &mut unit.leash {
        leash.patience = leash.patience.min(stats::RULES.leash_patience);
        leash.cooldown = leash.cooldown.min(stats::RULES.leash_reacquire_cooldown);
    }
    unit.radar_deploy = unit
        .radar_deploy
        .min(stats.radar.map_or(0, |radar| radar.deploy_ticks));
    if unit.retiring() {
        unit.progress = unit.progress.min(stats::RULES.retire_ticks - 1);
    }
    unit.queue.truncate(stats::ORDER_QUEUE_CAP);
    for rider in &mut unit.cargo {
        conform_rider(rider);
    }
}

fn conform_rider(rider: &mut Rider) {
    let stats = rider.kind.stats();
    rider.hp = rider.hp.min(stats.max_hp);
    rider.carrying = rider
        .carrying
        .min(stats.harvest.map_or(0, |harvest| harvest.capacity));
    conform_cooldowns(&mut rider.cooldowns, stats);
    if let Some(held) = &mut rider.point_defense {
        conform_point_defense(held, stats);
    }
}

fn conform_cooldowns(cooldowns: &mut [u32; stats::MAX_WEAPONS], stats: &UnitStats) {
    for (slot, cooldown) in cooldowns.iter_mut().enumerate() {
        let limit = stats
            .weapons
            .get(slot)
            .map_or(0, |weapon| weapon.cooldown_ticks);
        *cooldown = (*cooldown).min(limit);
    }
}

fn conform_point_defense(held: &mut PointDefense, stats: &UnitStats) {
    let Some(limit) = stats.point_defense else {
        return;
    };
    held.charges = held.charges.min(limit.charges);
    held.recharge = if held.charges == limit.charges {
        0
    } else {
        held.recharge.min(limit.recharge_ticks.saturating_sub(1))
    };
}

fn conform_building(building: &mut Building) {
    let kind = building.kind;
    if usize::from(building.tier) >= kind.tiers().len() {
        return;
    }
    let stats = building.stats();
    building.hp = building.hp.min(stats.max_hp);
    match &mut building.phase {
        BuildingPhase::Provisional => building.hp = crate::stats::site_start_hp(stats.max_hp),
        BuildingPhase::Site { progress } => {
            *progress = (*progress).min(stats.construction.build_ticks);
        }
        BuildingPhase::Upgrading { progress, prior_hp } => {
            *progress = (*progress).min(stats.construction.build_ticks);
            *prior_hp = (*prior_hp).min(kind.tier_stats(building.tier - 1).max_hp);
        }
        BuildingPhase::Built { .. } => {}
    }
    building.cooldown = building.cooldown.min(
        stats
            .weapons
            .first()
            .map_or(0, |weapon| weapon.cooldown_ticks),
    );
    if let (Some(magazine), Some(limit)) = (&mut building.magazine, kind.magazine()) {
        magazine.loaded = magazine.loaded.min(limit.capacity);
        magazine.ordered = magazine.ordered.min(limit.capacity - magazine.loaded);
        magazine.progress = if magazine.ordered == 0 {
            0
        } else {
            magazine.progress.min(limit.round_ticks.saturating_sub(1))
        };
    }
    if let (Some(launcher), Some(silo)) = (&mut building.launcher, kind.silo()) {
        launcher.ready = launcher.ready.min(silo.ready_ticks.saturating_sub(1));
    }
    building.salvage_credited = u32::try_from(salvage_credit(building)).unwrap_or(u32::MAX);
}

/// The launch and arrival of a flight lasting `duration` that is still under
/// way at `tick` and lands no later than `arrival`, or `None` when no such
/// flight fits.
fn refit_flight(tick: Tick, arrival: Tick, duration: Tick) -> Option<(Tick, Tick)> {
    let arrival = arrival.min(tick.saturating_add(duration).checked_sub(1)?);
    Some((arrival.checked_sub(duration)?, arrival))
}
