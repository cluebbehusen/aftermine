//! Missions: units the seat commands together for one purpose, in a phase
//! that persists between decisions so repeated scoring does not replan them.
//! Missions own only units that exist; production never works for one.
//!
//! Missions take units in a fixed order each decision: defense first, then
//! island settlements and local guards, then lift, then attacks, anti-air
//! clearing, strikes and raids, then scouting. Each takes from what
//! [`Missions::available`] leaves free when it runs. Between defense and the
//! rest, free wounded units go to a Repair Bay and sit out the other missions
//! while they heal.

use crate::decision::Ledger;
use crate::frame::{HomeFrame, doubled, ring};
use crate::map::{MapModel, UNREACHABLE};
use crate::memory::Memory;
use crate::profile::PersonalityTraits;
use aftermine_sim::observation::{BuildingObs, ObservationData, UnitObs};
use aftermine_sim::scenario::{BotDifficulty, BotStance};
use aftermine_sim::stats::Domain;
use aftermine_sim::{BuildingId, BuildingKind, Command, PlayerId, UnitId, UnitKind};
use chassis::grid::TilePos;
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;

mod air;
mod attack;
mod clear;
mod defense;
mod fight;
mod focus;
mod guarding;
mod lift;
pub(crate) mod meeting;
mod raid;
mod repair;
mod reserve;
mod rival;
mod scouting;
#[cfg(test)]
pub(crate) use scouting::STALE_TICKS;
mod settlement;
mod sortie;
mod strike;

pub(crate) use air::{Hazard, hazards};
pub(crate) use attack::{building_value, margin, minimum};
pub(crate) use defense::{GATHER_TILES, Shortfall, blast_at};
pub(crate) use focus::{Sighted, guns};
pub(crate) use lift::{carrier, payload};
pub(crate) use repair::{Meal, feeds, treating};
use scouting::seen_lately;
pub(crate) use scouting::{look, points};
pub(crate) use settlement::Settlement;
pub(crate) use strike::strike_need;

/// Missions the seat runs at once: a computation bound on the missions each
/// decision advances, above a scout at every scouting point a map can hold
/// together with the missions of every other kind in normal play.
pub(crate) const MISSION_CAP: usize = 128;

/// Units one mission holds: a computation bound on a mission's orders, above
/// any army a seat fields in normal play.
const UNIT_CAP: usize = 4_096;

/// The seat's missions, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Missions {
    /// The id the next mission takes.
    next: u64,
    list: Vec<Mission>,
    /// Since when a free army that could attack has not set out, an attack
    /// has been under way short of withdrawing, or production has sat idle,
    /// and the margin that wait has brought an attack's need down to.
    waiting: Option<Wait>,
}

/// A wait for an attack: since when, and the lowest margin it has earned.
/// An attack under way is held to that margin through its fight, however
/// the waiting step has changed since.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wait {
    since: u64,
    margin: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mission {
    id: u64,
    /// Tick the current phase began.
    since: u64,
    /// Members, by id.
    units: Vec<UnitId>,
    /// Where the members were last sent.
    goal: TilePos,
    task: Task,
}

/// What a mission is doing, with the phases its kind can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "task", rename_all = "snake_case", deny_unknown_fields)]
enum Task {
    Defend {
        asset: BuildingId,
        phase: DefendPhase,
    },
    Attack {
        target: Objective,
        phase: AttackPhase,
    },
    Scout {
        point: u16,
    },
    Lift {
        target: Objective,
        phase: LiftPhase,
    },
    Settle {
        target: settlement::Target,
        phase: settlement::SettlePhase,
    },
    Strike {
        target: Objective,
        phase: StrikePhase,
    },
    Raid {
        target: Objective,
        phase: RaidPhase,
    },
    Clear {
        aim: TilePos,
        phase: StrikePhase,
    },
}

impl Task {
    /// The objective an attack, lift, strike or raid goes after.
    fn target(&self) -> Option<Objective> {
        match *self {
            Task::Attack { target, .. }
            | Task::Lift { target, .. }
            | Task::Strike { target, .. }
            | Task::Raid { target, .. } => Some(target),
            Task::Defend { .. } | Task::Scout { .. } | Task::Clear { .. } | Task::Settle { .. } => {
                None
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum RaidPhase {
    Travel,
    Strike,
    Withdraw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum StrikePhase {
    Gather,
    Travel,
    Engage(fight::Fight),
    Withdraw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum LiftPhase {
    Load,
    Fly,
    Fight(fight::Fight),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum DefendPhase {
    /// A quiet local guard, kept by the guard pass at what known threats near
    /// its building call for. A defense that answers an attack there turns
    /// it to Engage with its guards aboard.
    Guard,
    /// Answering enemies at the building, owned by the defense pass.
    Engage { focus: Option<focus::Focus> },
    /// Holding briefly after the threat left, owned by the defense pass until
    /// it ends and the guard pass may form a guard again.
    Recover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum AttackPhase {
    Gather,
    /// On the way to a staging spot short of the known defenses' reach.
    Advance,
    /// Gathering at the staging spot before going in together.
    Stage,
    Travel,
    Engage(fight::Fight),
    Withdraw,
    Recover,
}

/// How a unit stepped out of its mission's way goes back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Back {
    Hunt(TilePos),
    Advance(TilePos),
    Run(TilePos),
}

impl Back {
    /// The queued order that takes `units` back.
    pub(crate) fn order(self, units: Vec<UnitId>) -> Command {
        match self {
            Self::Hunt(goal) => Command::Hunt {
                units,
                goal,
                queue: true,
            },
            Self::Advance(goal) => Command::Advance {
                units,
                goal,
                queue: true,
            },
            Self::Run(goal) => Command::Run {
                units,
                goal,
                queue: true,
            },
        }
    }
}

/// What a member of a mission does this decision.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Duty<'a> {
    /// In its mission's fight: the focus it shoots, and its way back.
    Fight {
        focus: Option<Sighted<'a>>,
        back: Back,
    },
    /// On its mission's way somewhere, and its way back on it.
    March(Back),
}

/// A unit a mission holds, with what it does this decision.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Member<'a> {
    pub(crate) unit: UnitId,
    pub(crate) mission: u64,
    pub(crate) duty: Duty<'a>,
}

/// An enemy building a mission goes after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Objective {
    owner: PlayerId,
    building: BuildingKind,
    anchor: TilePos,
}

/// What a mission is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "mission", rename_all = "snake_case")]
pub enum MissionKind {
    /// Lifts a builder, and an escort while known enemies stand near, to a
    /// resource site no own worker stands on.
    Settle {
        /// The building being established.
        building: BuildingKind,
        /// Its chosen footprint.
        anchor: TilePos,
    },
    /// Answers enemies threatening the seat's buildings around a Foundry.
    Defend {
        /// The Foundry the threats are nearest.
        asset: BuildingId,
    },
    /// Takes an army to a known or presumed enemy building.
    Attack {
        /// The building's owner.
        owner: PlayerId,
        /// What it is.
        building: BuildingKind,
        /// Its footprint anchor.
        anchor: TilePos,
    },
    /// Looks at a place the seat has not seen for a while.
    Scout {
        /// The place, by its index among the seat's scouting points.
        point: u16,
    },
    /// Flies ground units to an enemy building no ground route reaches.
    Lift {
        /// The building's owner.
        owner: PlayerId,
        /// What it is.
        building: BuildingKind,
        /// Its footprint anchor.
        anchor: TilePos,
    },
    /// Sends ground-attack aircraft at a known or presumed enemy building.
    Strike {
        /// The building's owner.
        owner: PlayerId,
        /// What it is.
        building: BuildingKind,
        /// Its footprint anchor.
        anchor: TilePos,
    },
    /// Sends a few raiders at an enemy harvest line or a lightly defended
    /// building, and back.
    Raid {
        /// The building's owner.
        owner: PlayerId,
        /// What it is.
        building: BuildingKind,
        /// Its footprint anchor.
        anchor: TilePos,
    },
    /// Sends ground-attack aircraft at enemy anti-air on ground the seat
    /// cannot walk to.
    Clear {
        /// Where the anti-air was last seen.
        aim: TilePos,
    },
}

/// Where a mission stands, as reports see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Keeps the local force needed for a base's protection.
    Guard,
    /// Holding a landing until the builder places its building.
    Found,
    /// Assembling at a rally point.
    Gather,
    /// On the way to its target.
    Travel,
    /// Gathering short of known defenses before going in together.
    Stage,
    /// Fighting what it was formed for.
    Engage,
    /// Pulling back from a fight it was losing.
    Withdraw,
    /// Its purpose is gone for now; it waits, then either resumes or lets its
    /// units go.
    Recover,
    /// Boarding carriers.
    Load,
    /// Carriers on their way to the landing.
    Fly,
    /// Landed units fighting.
    Fight,
}

/// An attack one decision launched, with what the seat believed when it
/// launched it. Reported to hosts for evaluation; never saved and never
/// read by a decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Launch {
    /// The attack's mission id.
    pub mission: u64,
    /// The attack and the building it went after.
    pub kind: MissionKind,
    /// The known army and guns the attack would meet, as its need counted
    /// them, each weighed by what it trades against the units sent.
    pub defense: u64,
    /// Per mille of the known army it would meet that the attack had to
    /// bring.
    pub margin: u64,
    /// Strength the attack needed: the known army it would meet, each
    /// weighed by what it trades against what would go, times the margin,
    /// never under the stance minimum.
    pub need: u64,
    /// Strength against buildings of the units sent, each weighed by what
    /// it trades against the army they would meet.
    pub sent: u64,
    /// The units sent, by id.
    pub units: Vec<UnitId>,
}

/// One mission as a decision left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MissionStatus {
    /// Stable for the mission's life.
    pub id: u64,
    /// What it is for.
    pub kind: MissionKind,
    /// Where it stands.
    pub phase: Phase,
    /// Tick the phase's timeout counts from: when it began, or a fight's
    /// last progress.
    pub since: u64,
    /// Ticks the phase should end within, if it has a deadline. A phase much
    /// older than this is a mission that failed to recover; a quiet guard
    /// has none.
    pub timeout: Option<u64>,
    /// Units it holds.
    pub units: u32,
    /// Where its units were last sent.
    pub goal: TilePos,
}

impl MissionKind {
    /// A short name for reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Settle { .. } => "settle",
            Self::Defend { .. } => "defend",
            Self::Attack { .. } => "attack",
            Self::Scout { .. } => "scout",
            Self::Lift { .. } => "lift",
            Self::Strike { .. } => "strike",
            Self::Raid { .. } => "raid",
            Self::Clear { .. } => "clear",
        }
    }
}

impl Phase {
    /// A short name for reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Guard => "guard",
            Self::Found => "found",
            Self::Gather => "gather",
            Self::Travel => "travel",
            Self::Stage => "stage",
            Self::Engage => "engage",
            Self::Withdraw => "withdraw",
            Self::Recover => "recover",
            Self::Load => "load",
            Self::Fly => "fly",
            Self::Fight => "fight",
        }
    }
}

impl Task {
    fn kind(self) -> MissionKind {
        match self {
            Self::Settle { target, .. } => MissionKind::Settle {
                building: target.kind(),
                anchor: target.anchor(),
            },
            Self::Defend { asset, .. } => MissionKind::Defend { asset },
            Self::Attack { target, .. } => MissionKind::Attack {
                owner: target.owner,
                building: target.building,
                anchor: target.anchor,
            },
            Self::Scout { point } => MissionKind::Scout { point },
            Self::Lift { target, .. } => MissionKind::Lift {
                owner: target.owner,
                building: target.building,
                anchor: target.anchor,
            },
            Self::Strike { target, .. } => MissionKind::Strike {
                owner: target.owner,
                building: target.building,
                anchor: target.anchor,
            },
            Self::Raid { target, .. } => MissionKind::Raid {
                owner: target.owner,
                building: target.building,
                anchor: target.anchor,
            },
            Self::Clear { aim, .. } => MissionKind::Clear { aim },
        }
    }

    fn phase(self) -> Phase {
        match self {
            Self::Defend { phase, .. } => match phase {
                DefendPhase::Guard => Phase::Guard,
                DefendPhase::Engage { .. } => Phase::Engage,
                DefendPhase::Recover => Phase::Recover,
            },
            Self::Attack { phase, .. } => match phase {
                AttackPhase::Gather => Phase::Gather,
                AttackPhase::Advance | AttackPhase::Travel => Phase::Travel,
                AttackPhase::Stage => Phase::Stage,
                AttackPhase::Engage { .. } => Phase::Engage,
                AttackPhase::Withdraw => Phase::Withdraw,
                AttackPhase::Recover => Phase::Recover,
            },
            Self::Scout { .. } => Phase::Travel,
            Self::Settle { phase, .. } => phase.phase(),
            Self::Lift { phase, .. } => match phase {
                LiftPhase::Load => Phase::Load,
                LiftPhase::Fly => Phase::Fly,
                LiftPhase::Fight { .. } => Phase::Fight,
            },
            Self::Strike { phase, .. } | Self::Clear { phase, .. } => match phase {
                StrikePhase::Gather => Phase::Gather,
                StrikePhase::Travel => Phase::Travel,
                StrikePhase::Engage { .. } => Phase::Engage,
                StrikePhase::Withdraw => Phase::Withdraw,
            },
            Self::Raid { phase, .. } => match phase {
                RaidPhase::Travel => Phase::Travel,
                RaidPhase::Strike => Phase::Engage,
                RaidPhase::Withdraw => Phase::Withdraw,
            },
        }
    }

    /// Ticks the current phase should end within.
    fn timeout(self) -> Option<u64> {
        Some(match self {
            Self::Settle { phase, .. } => return phase.timeout(),
            Self::Defend { phase, .. } => return defense::timeout(phase),
            Self::Attack { phase, .. } => attack::timeout(phase),
            Self::Scout { .. } => scouting::TRAVEL_TICKS,
            Self::Lift { phase, .. } => lift::timeout(phase),
            Self::Strike { phase, .. } => strike::timeout(phase),
            Self::Raid { phase, .. } => raid::timeout(phase),
            Self::Clear { phase, .. } => clear::timeout(phase),
        })
    }

    /// The enemy an engaged mission focuses, if it is engaged.
    fn focus(&mut self) -> Option<&mut Option<focus::Focus>> {
        match self {
            Self::Defend {
                phase: DefendPhase::Engage { focus },
                ..
            } => Some(focus),
            _ => self.fight_mut().map(|fight| &mut fight.focus),
        }
    }

    /// The fight of a mission in its fight phase.
    fn fight(mut self) -> Option<fight::Fight> {
        self.fight_mut().copied()
    }

    /// The fight of a mission in its fight phase, to update.
    fn fight_mut(&mut self) -> Option<&mut fight::Fight> {
        match self {
            Self::Attack {
                phase: AttackPhase::Engage(fight),
                ..
            }
            | Self::Lift {
                phase: LiftPhase::Fight(fight),
                ..
            }
            | Self::Strike {
                phase: StrikePhase::Engage(fight),
                ..
            }
            | Self::Clear {
                phase: StrikePhase::Engage(fight),
                ..
            } => Some(fight),
            _ => None,
        }
    }
}

impl Mission {
    /// Whether this is a quiet local guard: a defense mission in its Guard
    /// phase.
    fn guarding(&self) -> bool {
        matches!(
            self.task,
            Task::Defend {
                phase: DefendPhase::Guard,
                ..
            }
        )
    }

    /// Whether a gunship flies in this mission.
    fn flown_by_gunships(&self, observation: &ObservationData) -> bool {
        self.units
            .iter()
            .filter_map(|id| mine(observation, *id))
            .any(|unit| crate::gunship::gunship(unit.kind))
    }

    /// Whether the mission keeps its units from a defense. A defense keeps
    /// them while it fights for one of the seat's own buildings. An attack
    /// keeps them once it is fighting or staging, or while travelling in
    /// contact, since it may have met the enemy since the last decision. A
    /// scout keeps its scout, a lift its units once it has left the ground, a
    /// settlement its units while they fly, and a strike, clear or raid its
    /// units once they have set out and until they turn back.
    fn holds(&self, observation: &ObservationData) -> bool {
        match self.task {
            // An ally's defense lends its units back to the seat's own.
            Task::Defend { asset, phase } => {
                matches!(phase, DefendPhase::Engage { .. })
                    && observation
                        .my_buildings
                        .iter()
                        .any(|building| building.id == asset)
            }
            Task::Attack { phase, .. } => match phase {
                AttackPhase::Advance | AttackPhase::Stage | AttackPhase::Engage { .. } => true,
                AttackPhase::Travel => {
                    let members: Vec<&UnitObs> = self
                        .units
                        .iter()
                        .filter_map(|id| mine(observation, *id))
                        .collect();
                    attack::contact(observation, &members)
                }
                AttackPhase::Gather | AttackPhase::Withdraw | AttackPhase::Recover => false,
            },
            Task::Scout { .. } => true,
            Task::Lift { phase, .. } => phase != LiftPhase::Load,
            Task::Settle { phase, .. } => phase == settlement::SettlePhase::Fly,
            Task::Strike { phase, .. } | Task::Clear { phase, .. } => {
                matches!(phase, StrikePhase::Travel | StrikePhase::Engage { .. })
            }
            Task::Raid { phase, .. } => phase != RaidPhase::Withdraw,
        }
    }

    /// Whether the mission is an attack travelling to its target at a seat
    /// that does not call an army on its way back to defend.
    fn travels(&self, difficulty: BotDifficulty) -> bool {
        matches!(
            self.task,
            Task::Attack {
                phase: AttackPhase::Travel,
                ..
            }
        ) && !attack::lends(difficulty)
    }

    /// Remembers losing every member at `now`: a target an attack, lift or
    /// strike was committed to is given up for a while, a raid's target is
    /// left to other raids for a while, and a scout's point counts as seen, so
    /// the next scout is not sent the same way at once.
    fn record_loss(&self, memory: &mut Memory, now: u64) {
        match self.task {
            Task::Attack {
                target,
                phase:
                    AttackPhase::Advance
                    | AttackPhase::Stage
                    | AttackPhase::Travel
                    | AttackPhase::Engage { .. },
            }
            | Task::Lift {
                target,
                phase: LiftPhase::Fly | LiftPhase::Fight { .. },
            }
            | Task::Strike {
                target,
                phase: StrikePhase::Travel | StrikePhase::Engage { .. },
            } => memory.abandon(target.building, target.anchor, now),
            Task::Raid {
                target,
                phase: RaidPhase::Travel | RaidPhase::Strike,
            } => memory.raid(target.building, target.anchor, now),
            Task::Scout { point } => memory.saw(usize::from(point), now),
            Task::Settle { target, .. } => memory.fail(target.kind(), target.anchor(), now),
            _ => {}
        }
    }
}

impl Missions {
    /// What each member of a mission fighting or on the move does this
    /// decision, by unit id: in its fight, with the focus it shoots and how
    /// it goes back to the fight once stepped aside, or marching, with how
    /// it goes back on its way.
    pub(crate) fn duties<'a>(
        &self,
        observation: &'a ObservationData,
        difficulty: BotDifficulty,
        ledger: &Ledger,
    ) -> Vec<Member<'a>> {
        let mut members: Vec<Member<'a>> = self
            .list
            .iter()
            .filter_map(|mission| {
                let goal = mission.goal;
                let duty = match mission.task {
                    Task::Defend {
                        phase: DefendPhase::Engage { focus },
                        ..
                    } => Duty::Fight {
                        focus: focus.and_then(|focus| focus.sighted(observation)),
                        back: ledger
                            .pursued(mission.id)
                            .map_or(Back::Hunt(goal), |pursued| pursued.back),
                    },
                    Task::Defend {
                        phase: DefendPhase::Recover,
                        ..
                    } => Duty::March(Back::Run(goal)),
                    Task::Attack {
                        phase: AttackPhase::Travel,
                        ..
                    } if attack::marches(difficulty) => Duty::March(Back::Advance(goal)),
                    Task::Attack {
                        phase:
                            AttackPhase::Travel
                            | AttackPhase::Gather
                            | AttackPhase::Advance
                            | AttackPhase::Stage,
                        ..
                    }
                    | Task::Lift {
                        phase: LiftPhase::Fly,
                        ..
                    }
                    | Task::Raid {
                        phase: RaidPhase::Travel,
                        ..
                    } => Duty::March(Back::Hunt(goal)),
                    Task::Strike {
                        phase: StrikePhase::Travel,
                        ..
                    }
                    | Task::Clear {
                        phase: StrikePhase::Travel,
                        ..
                    } => Duty::March(Back::Run(goal)),
                    Task::Attack {
                        phase: AttackPhase::Withdraw,
                        ..
                    }
                    | Task::Raid {
                        phase: RaidPhase::Withdraw,
                        ..
                    }
                    | Task::Strike {
                        phase: StrikePhase::Withdraw,
                        ..
                    }
                    | Task::Clear {
                        phase: StrikePhase::Withdraw,
                        ..
                    } => Duty::March(Back::Run(goal)),
                    Task::Raid {
                        phase: RaidPhase::Strike,
                        ..
                    } => Duty::Fight {
                        focus: None,
                        back: Back::Hunt(goal),
                    },
                    task => {
                        let fight = task.fight()?;
                        Duty::Fight {
                            focus: fight.focus.and_then(|focus| focus.sighted(observation)),
                            back: Back::Hunt(goal),
                        }
                    }
                };
                Some((mission, duty))
            })
            .flat_map(|(mission, duty)| {
                mission.units.iter().map(move |unit| Member {
                    unit: *unit,
                    mission: mission.id,
                    duty,
                })
            })
            .collect();
        members.sort_unstable_by_key(|member| member.unit);
        members.dedup_by_key(|member| member.unit);
        members
    }

    /// Every mission's members, by mission id.
    pub(crate) fn rosters(&self) -> Vec<(u64, Vec<UnitId>)> {
        self.list
            .iter()
            .map(|mission| (mission.id, mission.units.clone()))
            .collect()
    }

    /// Every mission, by id.
    pub(crate) fn statuses(&self) -> Vec<MissionStatus> {
        self.list
            .iter()
            .map(|mission| MissionStatus {
                id: mission.id,
                kind: mission.task.kind(),
                phase: mission.task.phase(),
                since: mission
                    .task
                    .fight()
                    .map_or(mission.since, fight::Fight::progressed),
                timeout: mission.task.timeout(),
                units: u32::try_from(mission.units.len()).expect("mission sizes fit in u32"),
                goal: mission.goal,
            })
            .collect()
    }

    /// Drops members that are gone, and missions left without members or
    /// without the own or allied Foundry they defend, remembering what the
    /// lost ones were after. Units aboard a carrier are alive.
    pub(crate) fn prune(&mut self, observation: &ObservationData, memory: &mut Memory) {
        let mut carried: Vec<UnitId> = observation
            .my_carried_units
            .iter()
            .map(|unit| unit.id)
            .collect();
        carried.sort_unstable();
        let alive = |id: &UnitId| {
            observation
                .my_units
                .binary_search_by_key(id, |unit| unit.id)
                .is_ok()
                || carried.binary_search(id).is_ok()
        };
        for mission in &mut self.list {
            mission.units.retain(alive);
        }
        for mission in self.list.iter().filter(|mission| mission.units.is_empty()) {
            mission.record_loss(memory, observation.tick);
        }
        self.list.retain(|mission| {
            !mission.units.is_empty()
                && match mission.task {
                    Task::Defend { asset, .. } => observation
                        .my_buildings
                        .iter()
                        .chain(&observation.ally_buildings)
                        .any(|building| building.id == asset),
                    Task::Attack { .. }
                    | Task::Scout { .. }
                    | Task::Lift { .. }
                    | Task::Settle { .. }
                    | Task::Strike { .. }
                    | Task::Raid { .. }
                    | Task::Clear { .. } => true,
                }
        });
    }

    /// Units a mission other than a raid holds, by id.
    pub(crate) fn held_outside_raids(&self) -> Vec<UnitId> {
        let mut held: Vec<UnitId> = self
            .list
            .iter()
            .filter(|mission| !matches!(mission.task, Task::Raid { .. }))
            .flat_map(|mission| mission.units.iter().copied())
            .collect();
        held.sort_unstable();
        held
    }

    /// Units no mission holds, by id, never a drone, which flies for its host
    /// alone. A defense at a seat of `borrow` difficulty may also take units
    /// that a recovering defense or an attack out of contact would lend it.
    fn available(
        &self,
        observation: &ObservationData,
        borrow: Option<BotDifficulty>,
    ) -> Vec<UnitId> {
        let mut owned: Vec<UnitId> = self
            .list
            .iter()
            .filter(|mission| {
                borrow.is_none_or(|difficulty| {
                    mission.holds(observation) || mission.travels(difficulty)
                })
            })
            .flat_map(|mission| mission.units.iter().copied())
            .collect();
        owned.sort_unstable();
        observation
            .my_units
            .iter()
            .filter(|unit| !unit.kind.stats().docks())
            .map(|unit| unit.id)
            .filter(|id| owned.binary_search(id).is_err())
            .collect()
    }

    /// Whether `unit` belongs to a lift.
    fn lifts(&self, unit: UnitId) -> bool {
        self.list.iter().any(|mission| {
            matches!(mission.task, Task::Lift { .. }) && mission.units.contains(&unit)
        })
    }

    /// Units no mission holds that may take orders: a unit sitting out after
    /// its order found no route joins no mission, since it would be sent
    /// nowhere, a wounded unit at or bound for a Repair Bay stays there, and
    /// a defense's reserve waits at its post.
    fn free(&self, observation: &ObservationData, ledger: &Ledger) -> Vec<UnitId> {
        let mut free = self.available(observation, None);
        free.retain(|unit| {
            !ledger.stuck(*unit) && !ledger.docked(*unit) && !ledger.reserved(*unit)
        });
        free
    }

    /// Own units workers may weld: those no mission holds, and the members
    /// of attacks regrouping, in id order.
    pub(crate) fn patients(&self, observation: &ObservationData, ledger: &Ledger) -> Vec<UnitId> {
        let mut patients = self.free(observation, ledger);
        for mission in &self.list {
            if let Task::Attack {
                phase: AttackPhase::Gather | AttackPhase::Recover,
                ..
            } = mission.task
            {
                patients.extend(&mission.units);
            }
        }
        patients.sort_unstable();
        patients.dedup();
        patients
    }

    /// Takes `units` out of every mission, dropping missions left empty.
    fn release(&mut self, units: &[UnitId]) {
        for mission in &mut self.list {
            mission.units.retain(|id| !units.contains(id));
        }
        self.list.retain(|mission| !mission.units.is_empty());
    }

    /// Takes `units` out of every mission but the one at `keep`.
    fn release_from_others(&mut self, keep: usize, units: &[UnitId]) {
        let id = self.list[keep].id;
        for mission in self.list.iter_mut().filter(|mission| mission.id != id) {
            mission.units.retain(|unit| !units.contains(unit));
        }
        self.list.retain(|mission| !mission.units.is_empty());
    }

    /// Where the mission `id` stands in the list, while it runs.
    fn index_of(&self, id: u64) -> Option<usize> {
        self.list.iter().position(|mission| mission.id == id)
    }

    /// The ids of the missions whose task is of `kind`, oldest first.
    fn ids(&self, kind: fn(&Task) -> bool) -> Vec<u64> {
        self.list
            .iter()
            .filter(|mission| kind(&mission.task))
            .map(|mission| mission.id)
            .collect()
    }

    /// The targets missions of `kind` other than `except` go after, and
    /// `also`: what another mission of that kind may not take.
    fn held(
        &self,
        kind: fn(&Task) -> bool,
        except: Option<u64>,
        also: &[Objective],
    ) -> Vec<Objective> {
        self.list
            .iter()
            .filter(|mission| kind(&mission.task) && Some(mission.id) != except)
            .filter_map(|mission| mission.task.target())
            .chain(also.iter().copied())
            .collect()
    }

    /// Rejects restored missions that could not have been recorded by `now`
    /// on a map of the given size with `points` scouting points.
    pub(crate) fn validate(
        &self,
        now: u64,
        width: i32,
        height: i32,
        points: usize,
    ) -> Result<(), String> {
        if self.list.len() > MISSION_CAP {
            return Err("checkpoint holds too many missions".into());
        }
        let ordered = self.list.windows(2).all(|pair| pair[0].id < pair[1].id);
        // Missions form a few at a time, so a counter far ahead of the tick
        // was not recorded by this seat and could overflow.
        let exhausted =
            self.next == u64::MAX || self.next > (now + 1).saturating_mul(MISSION_CAP as u64);
        if !ordered || exhausted || self.list.last().is_some_and(|last| last.id >= self.next) {
            return Err("checkpoint mission ids are out of order".into());
        }
        if self
            .waiting
            .is_some_and(|wait| wait.since > now || wait.margin > attack::largest_margin())
        {
            return Err("checkpoint mission could not have been recorded".into());
        }
        let on_map = |tile: TilePos| (0..width).contains(&tile.x) && (0..height).contains(&tile.y);
        for mission in &self.list {
            let sorted = mission.units.windows(2).all(|pair| pair[0] < pair[1]);
            if !sorted || mission.units.is_empty() || mission.units.len() > UNIT_CAP {
                return Err("checkpoint mission units are malformed".into());
            }
            let target_on_map = match mission.task {
                Task::Settle { target, .. } => on_map(target.anchor()),
                Task::Scout { point } => usize::from(point) < points,
                Task::Clear { aim, .. } => on_map(aim),
                ref task => task.target().is_none_or(|target| on_map(target.anchor)),
            };
            let progressed = mission.task.fight().map_or(0, fight::Fight::progressed);
            // A structure focus names a footprint on the map, as a target does.
            let focus_on_map = match mission.task.clone().focus().copied().flatten() {
                Some(focus::Focus::Structure(target)) => on_map(target.anchor),
                _ => true,
            };
            if mission.since > now
                || progressed > now
                || !on_map(mission.goal)
                || !target_on_map
                || !focus_on_map
            {
                return Err("checkpoint mission could not have been recorded".into());
            }
        }
        let mut owned: Vec<UnitId> = self
            .list
            .iter()
            .flat_map(|mission| mission.units.iter().copied())
            .collect();
        owned.sort_unstable();
        if owned.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("checkpoint missions share a unit".into());
        }
        Ok(())
    }
}

/// Whether `unit` has a weapon for `domain`.
fn hits(unit: &UnitObs, domain: Domain) -> bool {
    unit.kind
        .stats()
        .weapons
        .iter()
        .any(|weapon| weapon.targets.covers(domain))
}

/// Whether defenders reach a unit of `kind` at once rather than hunt it:
/// ground artillery, which shells them from beyond reach, or a crusher, which
/// goes over whatever stands before it and never turns on a machine.
fn reached(kind: UnitKind) -> bool {
    artillery(kind) || kind.crushes()
}

/// Whether `kind` is ground artillery: a walking gun that shells ground over
/// terrain.
fn artillery(kind: UnitKind) -> bool {
    let stats = kind.stats();
    stats.domain == Domain::Ground
        && stats
            .weapons
            .iter()
            .any(|weapon| weapon.indirect && weapon.targets.ground)
}

/// Whether `unit` is a ground unit on ground other than `home`, which it
/// cannot leave without carriers.
pub(crate) fn stranded(unit: &crate::memory::SeenUnit, map: &MapModel, home: Option<u32>) -> bool {
    let ground = map.component(unit.tile);
    unit.kind.stats().domain == Domain::Ground && ground.is_some() && ground != home
}

/// A remembered enemy unit's price, discounted by how sure the seat is it is
/// still there, except that a stranded one counts in full until forgotten.
fn remembered(unit: &crate::memory::SeenUnit, map: &MapModel, home: Option<u32>, now: u64) -> u64 {
    if stranded(unit, map, home) {
        u64::from(unit.kind.stats().cost)
    } else {
        unit.value(now)
    }
}

/// A unit's price, discounted by its missing health, as strength against
/// machines: a breacher brings only the share of it its weapon deals a
/// machine of what it deals a structure.
fn value(unit: &UnitObs) -> u64 {
    worth(unit.kind, unit.hp) * against_machines(unit.kind) / 1_000
}

/// A unit's price, discounted by its missing health.
pub(crate) fn worth(kind: UnitKind, hp: u32) -> u64 {
    let stats = kind.stats();
    u64::from(stats.cost) * u64::from(hp) / u64::from(stats.max_hp.max(1))
}

/// A remembered enemy unit's whole price as strength against machines while
/// the seat remembers where it stood, as a defense judges the place it would
/// fight.
pub(crate) fn located(unit: &crate::memory::SeenUnit, now: u64) -> u64 {
    unit.located(now) * against_machines(unit.kind) / 1_000
}

/// Per mille of its price a unit brings against machines: what its primary
/// weapon deals a machine of what it deals a structure, and all of it for a
/// weapon that deals both alike.
fn against_machines(kind: UnitKind) -> u64 {
    kind.stats()
        .weapons
        .first()
        .and_then(|weapon| {
            weapon.building_damage.map(|structure| {
                u64::from(weapon.damage) * 1_000 / u64::from(structure.max(weapon.damage).max(1))
            })
        })
        .unwrap_or(1_000)
}

/// Whether `kind` is a breacher: its weapon deals structures more than
/// machines, so it goes after buildings and counts against them.
pub(crate) fn breacher(kind: UnitKind) -> bool {
    against_machines(kind) < 1_000
}

/// A breacher's price, discounted by its missing health, as strength against
/// buildings; nothing for any other unit.
fn against_buildings(unit: &UnitObs) -> u64 {
    if breacher(unit.kind) {
        worth(unit.kind, unit.hp)
    } else {
        0
    }
}

/// A unit of `kind` at `hp`, valued by cost and health like [`value`],
/// against ground and against air: nothing against a domain it cannot hit.
fn force(kind: UnitKind, hp: u32) -> [u64; 2] {
    let stats = kind.stats();
    let worth = worth(kind, hp) * against_machines(kind) / 1_000;
    [Domain::Ground, Domain::Air].map(|domain| {
        if stats
            .weapons
            .iter()
            .any(|weapon| weapon.targets.covers(domain))
        {
            worth
        } else {
            0
        }
    })
}

/// The summed `force` of the seat's units among `ids`, aboard carriers or
/// not, each counted once.
fn strength(
    observation: &ObservationData,
    ids: impl IntoIterator<Item = UnitId>,
    force: impl Fn(UnitKind, u32) -> [u64; 2],
) -> [u64; 2] {
    held(observation, ids)
        .into_iter()
        .map(|(kind, hp)| force(kind, hp))
        .fold([0; 2], |sum, value| [sum[0] + value[0], sum[1] + value[1]])
}

/// The kind and health of each of `ids`, the seat's units in sight or
/// carried, each counted once.
fn held(
    observation: &ObservationData,
    ids: impl IntoIterator<Item = UnitId>,
) -> Vec<(UnitKind, u32)> {
    let mut ids: Vec<_> = ids.into_iter().collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| {
            mine(observation, id).map(|u| (u.kind, u.hp)).or_else(|| {
                observation
                    .my_carried_units
                    .iter()
                    .find(|u| u.id == id)
                    .map(|u| (u.kind, u.hp))
            })
        })
        .collect()
}

/// `ids`, the seat's units in sight or carried, as the chart weighs them:
/// each kind at its worth.
fn held_force(
    observation: &ObservationData,
    ids: impl IntoIterator<Item = UnitId>,
) -> Vec<(crate::counters::Piece, u64)> {
    held(observation, ids)
        .into_iter()
        .map(|(kind, hp)| (crate::counters::Piece::Unit(kind), worth(kind, hp)))
        .collect()
}

fn mine(observation: &ObservationData, id: UnitId) -> Option<&UnitObs> {
    observation
        .my_units
        .binary_search_by_key(&id, |unit| unit.id)
        .ok()
        .map(|index| &observation.my_units[index])
}

fn insert(ids: &mut Vec<UnitId>, id: UnitId) {
    if let Err(index) = ids.binary_search(&id) {
        ids.insert(index, id);
    }
}

/// Takes `units` in order while one could still add to a domain, ground then
/// air, where `have` falls short of `need`, at most `room` of them, adding
/// to `have` the `force` each brings against ground and air.
fn fill<'a>(
    units: impl IntoIterator<Item = &'a UnitObs>,
    need: [u64; 2],
    have: &mut [u64; 2],
    room: usize,
    force: impl Fn(&UnitObs) -> [u64; 2],
) -> Vec<UnitId> {
    let mut taken = Vec::new();
    for unit in units {
        if taken.len() >= room || (have[0] >= need[0] && have[1] >= need[1]) {
            break;
        }
        if [Domain::Ground, Domain::Air]
            .into_iter()
            .enumerate()
            .any(|(index, domain)| have[index] < need[index] && hits(unit, domain))
        {
            let added = force(unit);
            *have = [have[0] + added[0], have[1] + added[1]];
            taken.push(unit.id);
        }
    }
    taken
}

/// What `building` is worth going after from `distance` away: its price per
/// distance, a hundred added to the distance so near targets do not swamp
/// the rest.
fn distant_worth(building: BuildingKind, distance: u64) -> u64 {
    let cost = building.base_stats().construction.cost;
    u64::from(cost) * 1_000 / (100 + distance)
}

/// Whether a ground unit could stand on `tile` of `island` as far as the seat
/// knows: no known building, its own, an ally's or an enemy's, and no rock or
/// scrap covers it.
fn open(observation: &ObservationData, map: &MapModel, tile: TilePos, island: u32) -> bool {
    map.component(tile) == Some(island)
        && !observation.known_scrap_at(tile)
        && !observation.known_rock_at(tile)
        && !observation
            .enemy_buildings
            .iter()
            .chain(&observation.my_buildings)
            .chain(&observation.ally_buildings)
            .any(|building| {
                crate::frame::gap(building.anchor, building.kind.size(), tile, (1, 1)) < 0
            })
}

/// The tile beside the footprint of `building` at `anchor` nearest the
/// seat's start by ground, or `None` if no ground route reaches it.
fn approach(
    map: &MapModel,
    me: PlayerId,
    frame: HomeFrame,
    building: BuildingKind,
    anchor: TilePos,
) -> Option<TilePos> {
    ring(anchor, building.size())
        .filter(|tile| map.distance(me, *tile) != UNREACHABLE)
        .min_by_key(|tile| {
            (
                map.distance(me, *tile),
                frame.rank(frame.home, doubled(*tile)),
            )
        })
}

/// What one decision works out once for every mission that asks: known fire,
/// the targets there are, whether ground reaches any of them, what offense
/// leaves at home, and the army at home a lift could take. It lives only as
/// long as that decision.
pub(crate) struct Scratch {
    /// The seat's frame.
    pub(crate) frame: HomeFrame,
    /// Known fire against aircraft.
    pub(crate) air: Vec<Hazard>,
    /// Known fire against ground units.
    pub(crate) ground: Vec<Hazard>,
    /// Known enemy buildings, and hostile starts not seen cleared.
    objectives: Vec<Objective>,
    /// Whether the seat knows of targets and ground reaches none of them.
    pub(crate) severed: bool,
    /// The enemy attacks, strikes and lifts go after first, when there are
    /// several, as the missions stood when the decision began: production
    /// and investments prepare for the same enemy the missions go after.
    pub(crate) rival: Option<PlayerId>,
    /// What offense leaves home against ground and against aircraft, before
    /// the units out defending count. A seat whose ground reaches no
    /// enemy adds its free clearing gunships, which leave regardless, so they
    /// let nothing else leave in their place.
    pub(crate) reserve: reserve::Keep,
    /// Value against ground of the units a lift could take: those at home
    /// without cutting into the reserve, or those on other own ground no
    /// target stands on, whichever bring more.
    pub(crate) payload: u64,
    /// Value of the known armed enemy ground units on ground connected to the
    /// seat's start.
    pub(crate) invaders: u64,
    /// Whether free gunships go at the anti-air around the next lift's target
    /// rather than carry the lift. Worked out once per decision, after the
    /// rest, by [`Missions::gunships_clear`].
    pub(crate) gunships_clear: bool,
    /// The targets attacks could go after, worked out when an attack first
    /// asks.
    targets: OnceCell<attack::Targets>,
}

impl Scratch {
    /// Anchors of known enemy Foundries and of hostile starts not seen cleared.
    pub(crate) fn enemy_foundries(&self) -> impl Iterator<Item = TilePos> + '_ {
        self.objectives
            .iter()
            .filter(|objective| objective.building == BuildingKind::Foundry)
            .map(|objective| objective.anchor)
    }

    /// Works these out for `observation`, after memory has seen it.
    pub(crate) fn new(
        observation: &ObservationData,
        map: &MapModel,
        frame: HomeFrame,
        memory: &Memory,
        stance: BotStance,
        traits: PersonalityTraits,
        missions: &Missions,
    ) -> Self {
        let mut reserve = reserve::Keep::home(observation, map, (memory, missions), stance);
        let objectives = objectives(observation, map);
        let severed = !objectives.is_empty()
            && objectives.iter().all(|objective| {
                approach(
                    map,
                    observation.me,
                    frame,
                    objective.building,
                    objective.anchor,
                )
                .is_none()
            });
        let targeted: Vec<u32> = objectives
            .iter()
            .filter_map(|objective| map.component(objective.anchor))
            .collect();
        let free = missions.available(observation, None);
        if severed {
            reserve.add(
                0,
                free.iter()
                    .filter_map(|id| mine(observation, *id))
                    .filter(|unit| clear::clearing_gunship(unit))
                    .map(attack::striking)
                    .sum::<u64>(),
            );
        }
        let (home, elsewhere) = payload(observation, map, &targeted, &free);
        let payload = missions
            .liftable(observation, map, &reserve, home)
            .max(elsewhere);
        let mut scratch = Self {
            frame,
            air: hazards(observation, map, memory, Domain::Air),
            ground: hazards(observation, map, memory, Domain::Ground),
            objectives,
            severed,
            rival: None,
            reserve,
            payload,
            invaders: reserve::threat(map, memory, observation.me),
            gunships_clear: false,
            targets: OnceCell::new(),
        };
        scratch.rival = missions.rival(&scratch, observation, map, traits);
        scratch
    }
}

/// Known enemy buildings, and hostile starts not seen cleared.
fn objectives(observation: &ObservationData, map: &MapModel) -> Vec<Objective> {
    observation
        .enemy_buildings
        .iter()
        .map(|building| Objective {
            owner: building.player,
            building: building.kind,
            anchor: building.anchor,
        })
        .chain(map.hostiles(observation.me).filter_map(|owner| {
            let start = Objective {
                owner,
                building: BuildingKind::Foundry,
                anchor: map.start(owner)?,
            };
            standing(observation, start).then_some(start)
        }))
        .collect()
}

/// Whether `target` may still stand: it is known, or its ground is out of
/// sight.
fn standing(observation: &ObservationData, target: Objective) -> bool {
    let seen = crate::frame::tiles_of(target.anchor, target.building.size())
        .any(|tile| observation.visible(tile));
    known(observation, target).is_some() || !seen
}

/// Whether `target`, a known enemy building or a hostile start, is presumed
/// held: the seat knows it, or has not seen its owner's start lately. A start
/// seen empty stays cleared out of sight until it is worth another look.
fn presumed(
    observation: &ObservationData,
    map: &MapModel,
    memory: &Memory,
    target: Objective,
) -> bool {
    known(observation, target).is_some()
        || !seen_lately(map, memory, observation.me, target.owner, observation.tick)
}

/// The enemy building the seat knows of as `target`.
fn known(observation: &ObservationData, target: Objective) -> Option<&BuildingObs> {
    observation.enemy_buildings.iter().find(|building| {
        (building.player, building.kind, building.anchor)
            == (target.owner, target.building, target.anchor)
    })
}

fn run(units: Vec<UnitId>, goal: TilePos) -> Command {
    Command::Run {
        units,
        goal,
        queue: false,
    }
}

/// Sends `units` away from a fight to `goal`. A seat that handles its units
/// one at a time sends those that fire on the move by Advance, one order for
/// each speed among them so none waits for a slower one, firing as they go,
/// and the rest running; with no room for all those orders, or at a lower
/// rung, all run. Every unit counts as running this decision. False when
/// nothing was ordered.
fn withdraw(
    observation: &ObservationData,
    units: &[UnitId],
    goal: TilePos,
    ledger: &mut Ledger,
) -> bool {
    let mut speeds: Vec<(chassis::fx::Fx, Vec<UnitId>)> = Vec::new();
    let mut rest = Vec::new();
    for id in units {
        match mine(observation, *id).filter(|unit| crate::micro::fires_moving(unit.kind)) {
            Some(unit) if ledger.handles_units() => {
                let speed = unit.kind.stats().speed;
                match speeds.iter_mut().find(|(at, _)| *at == speed) {
                    Some((_, group)) => group.push(*id),
                    None => speeds.push((speed, vec![*id])),
                }
            }
            _ => rest.push(*id),
        }
    }
    let orders = speeds.len() + usize::from(!rest.is_empty());
    let sent = if speeds.is_empty() || usize::try_from(ledger.room()).unwrap_or(0) < orders {
        ledger.order(run(units.to_vec(), goal))
    } else {
        speeds.sort_by_key(|(speed, _)| *speed);
        for (_, group) in speeds {
            ledger.order(Command::Advance {
                units: group,
                goal,
                queue: false,
            });
        }
        rest.is_empty() || ledger.order(run(rest, goal))
    };
    if sent {
        ledger.withdraw(units);
    }
    sent
}

fn hunt(units: Vec<UnitId>, goal: TilePos) -> Command {
    Command::Hunt {
        units,
        goal,
        queue: false,
    }
}
