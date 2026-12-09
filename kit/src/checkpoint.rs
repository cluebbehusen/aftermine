//! Session continuation without executing historical ticks.
//!
//! Player saves wrap this checkpoint; replay origins carry only the
//! world. Controller memory is part of continuation, not world state. A
//! checkpoint another sim wrote continues under this build's rules once
//! [`SessionCheckpoint::conform`] has fitted its world to today's stats.

use crate::controller::{ControllerCheckpoint, SeatController};
use crate::{GameReplay, stats::LiveMatchStats};
use aftermine_sim::{ForeignState, PlayerCommand, PlayerId, SIM_VERSION, Scenario, State};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

/// Session envelope revision, separate from simulation and controller
/// revisions. A checkpoint from another sim loads when it still reads and
/// passes the checks, so this moves only when a saved value changes meaning,
/// which no check can catch.
pub const VERSION: u32 = 1;
/// Encoded checkpoint load bound.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;
/// Magic bytes that open a player save file.
pub const SAVE_MAGIC: &[u8; 8] = b"AFTERSAV";

/// World and command sources at the boundary before the next tick executes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionCheckpoint<S = State> {
    version: u32,
    sim_version: u32,
    scenario: Scenario,
    state: S,
    snapshot_binding: u64,
    bots: Vec<ControllerCheckpoint>,
    pending: Vec<PlayerCommand>,
    stats: Option<LiveMatchStats>,
}

/// Validated parts ready for a host to install together.
pub struct RestoredSession {
    /// Authored match setup.
    pub scenario: Scenario,
    /// Exact world at the saved boundary.
    pub state: State,
    /// Controllers in canonical seat order.
    pub bots: Vec<SeatController>,
    /// Inputs that have not executed or entered the command record yet.
    pub pending: Vec<PlayerCommand>,
    /// Incremental statistics, when the host tracks them.
    pub stats: Option<LiveMatchStats>,
}

impl SessionCheckpoint {
    /// Cheap metadata for an already captured checkpoint.
    pub fn metadata(&self) -> (&str, u64) {
        (&self.scenario.name, self.state.current_tick())
    }

    /// Each seat's team tag, in seat order, so a host can count teams
    /// without restoring the session.
    pub fn team_tags(&self) -> impl Iterator<Item = Option<u8>> + '_ {
        self.scenario.players.iter().map(|player| player.team)
    }

    /// Starts a world-only recording by `build` at this session boundary.
    pub fn recording(&self, build: &crate::build::BuildIdentity) -> Result<GameReplay> {
        self.validate_world()?;
        Ok(GameReplay::with_origin(
            SIM_VERSION,
            build.label(),
            self.scenario.clone(),
            crate::recording::WorldOrigin::capture(&self.scenario, &self.state)?,
        )?)
    }

    /// Borrows a quiescent host after its tick and statistics update have finished.
    /// Does not run controllers, drain inputs, or advance the simulation.
    /// The host must supply the scenario that produced this world. The binding
    /// detects later mismatches; it does not prove the world's historical origin.
    pub fn capture(
        scenario: &Scenario,
        state: &State,
        bots: &[SeatController],
        pending: &[PlayerCommand],
        stats: Option<&LiveMatchStats>,
    ) -> Result<Self> {
        let checkpoint = Self {
            version: VERSION,
            sim_version: SIM_VERSION,
            scenario: scenario.clone(),
            state: state.clone(),
            snapshot_binding: snapshot_binding(scenario, state),
            bots: bots.iter().map(SeatController::checkpoint).collect(),
            pending: pending.to_vec(),
            stats: stats.cloned(),
        };
        checkpoint.validate_world()?;
        ensure!(
            roster(bots) == checkpoint.expected_seats(),
            "controller roster mismatch"
        );
        Ok(checkpoint)
    }

    fn expected_seats(&self) -> Vec<PlayerId> {
        self.scenario
            .players
            .iter()
            .enumerate()
            .filter(|(_, seat)| seat.bot && seat.bot_config.is_some())
            .map(|(seat, _)| PlayerId::from_index(seat))
            .collect()
    }

    fn validate_world(&self) -> Result<()> {
        ensure!(
            self.version == VERSION,
            "unsupported session checkpoint version {}",
            self.version
        );
        self.state
            .validate_invariants()
            .context("checkpoint world")?;
        ensure!(
            self.snapshot_binding == snapshot_binding(&self.scenario, &self.state),
            "checkpoint scenario/world binding mismatch"
        );
        validate_setup(&self.scenario, &self.state)?;
        ensure!(
            self.pending.len() <= 65_536
                && self
                    .pending
                    .iter()
                    .all(|command| usize::from(command.player.0) < self.state.players().len()),
            "invalid pending command roster or count"
        );
        if let Some(stats) = &self.stats {
            stats.validate_checkpoint(&self.state)?;
        }
        Ok(())
    }

    /// Validates all parts before handing a usable session to the host.
    pub fn restore(self) -> Result<RestoredSession> {
        self.validate_world()?;
        ensure!(
            self.bots.len() == self.expected_seats().len(),
            "controller roster mismatch"
        );
        let opponent_map = crate::controller::OpponentMap::new(&self.scenario);
        let bots = self
            .bots
            .iter()
            .map(|checkpoint| {
                SeatController::restore(checkpoint, &self.scenario, &self.state, &opponent_map)
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(anyhow::Error::msg)?;
        ensure!(
            roster(&bots) == self.expected_seats(),
            "controller seat order mismatch"
        );
        Ok(RestoredSession {
            scenario: self.scenario,
            state: self.state,
            bots,
            pending: self.pending,
            stats: self.stats,
        })
    }
}

impl SessionCheckpoint<ForeignState> {
    /// This checkpoint, written by another sim, with its world brought
    /// within today's stats and checked as one this build wrote would be.
    pub fn conform(self) -> Result<SessionCheckpoint> {
        let Self {
            version,
            sim_version,
            scenario,
            state,
            snapshot_binding: saved_binding,
            bots,
            pending,
            stats,
        } = self;
        ensure!(
            version == VERSION,
            "unsupported session checkpoint version {version}"
        );
        ensure!(
            saved_binding == binding(&scenario, state.hash()),
            "checkpoint scenario/world binding mismatch"
        );
        let state = state.conform().context("checkpoint world")?;
        let checkpoint = SessionCheckpoint {
            version,
            sim_version,
            snapshot_binding: snapshot_binding(&scenario, &state),
            scenario,
            state,
            bots,
            pending,
            stats,
        };
        checkpoint.validate_world()?;
        Ok(checkpoint)
    }
}

fn roster(bots: &[SeatController]) -> Vec<PlayerId> {
    bots.iter().map(SeatController::player).collect()
}

pub(crate) fn validate_setup(scenario: &Scenario, state: &State) -> Result<()> {
    same_setup(&scenario.build().context("checkpoint scenario")?, state)
}

/// Whether `state` can be a world of the match `initial` belongs to: the
/// same mode, map dimensions, and seats on the same teams.
pub(crate) fn same_setup(initial: &State, state: &State) -> Result<()> {
    ensure!(
        initial.mode() == state.mode(),
        "checkpoint scenario mode mismatch"
    );
    ensure!(
        initial.map().width() == state.map().width()
            && initial.map().height() == state.map().height(),
        "checkpoint map dimensions mismatch"
    );
    ensure!(
        initial.players().len() == state.players().len()
            && initial
                .players()
                .iter()
                .zip(state.players())
                .all(|(a, b)| a.team == b.team),
        "checkpoint seats mismatch"
    );
    Ok(())
}

pub(crate) fn snapshot_binding(scenario: &Scenario, state: &State) -> u64 {
    binding(scenario, state.hash())
}

fn binding(scenario: &Scenario, world: u64) -> u64 {
    chassis::hash::state_hash(&(scenario, world))
}

#[cfg(test)]
mod tests;
