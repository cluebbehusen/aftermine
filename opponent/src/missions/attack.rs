//! The attack mission: when the free army, above a stance-bounded minimum,
//! can beat the known army it would meet at a known or presumed enemy
//! building, the army gathers near home, travels, fights, withdraws from a
//! losing fight, and recovers to go again or disband. Above the lowest rung
//! it stops short of known defenses on the way to gather again, then goes in
//! together. Against known defenses free Sappers join while it regroups, and
//! each blows up the nearest defense once the fight begins.

use super::Scratch;
use super::defense::{GATHER_TILES, artillery, battery, lobs};
use super::fight::Fight;
use super::raid::{aim, blast};
use super::reserve::LOCAL_REACH;
use super::{
    AttackPhase, MISSION_CAP, Mission, Missions, Objective, Task, UNIT_CAP, against_buildings,
    approach, breacher, distant_worth, hits, hunt, insert, known, mine, presumed, run, standing,
    value,
};
use crate::composition::{self, Role};
use crate::counters::{Piece, weigh, weight};
use crate::decision::Ledger;
use crate::frame::{HomeFrame, doubled, footprint_centre, gap, ring};
use crate::map::{MapModel, UNREACHABLE};
use crate::memory::Memory;
use crate::profile::ResolvedProfile;
use aftermine_sim::observation::{BuildingObs, ObservationData, UnitObs};
use aftermine_sim::scenario::{BotDifficulty, BotStance};
use aftermine_sim::stats::Domain;
use aftermine_sim::{BuildingKind, Command, PlayerId, UnitId, UnitKind};
use chassis::fx::Fx;
use chassis::grid::{Grid, TilePos};
use chassis::rng::Pcg32;
use std::cell::OnceCell;
use std::cmp::Reverse;

/// Tiles between a member and an enemy that make contact.
pub(super) const CONTACT_TILES: i32 = 8;

/// Tiles around a target inside which known enemies defend it.
const DEFENSE_TILES: i32 = 10;

/// Ground distance from the seat's start, in tenths of a tile, inside which
/// the army gathers.
const RALLY_REACH: u16 = 80;

/// Tiles around the start searched for the rally point.
const RALLY_SEARCH: i32 = 10;

/// Tenths of a tile a walk to a target may be longer than the shortest and
/// still count as a way there: which known defenses an attack expects to
/// pass, not a count of anything it sends.
const ROUTE_SLACK: u16 = 30;

/// Empty tiles a staging spot keeps beyond the reach of known defenses and
/// of the guns shelling the army, and from every known enemy building.
const STAGE_SPACE: i32 = 3;

/// Tiles from its staging spot within which a member has arrived there.
const STAGE_TILES: i32 = 5;

/// Tiles from a member within which a hostile shell's impact puts the army
/// under fire.
const SHELLED_TILES: i32 = 2;

/// Ticks without an attack that lower the margin one step.
const WAIT_STEP: u64 = 2_400;

/// Per-mille margin one waiting step removes, and the floor it stops at.
const WAIT_RELIEF: u64 = 250;
const MARGIN_FLOOR: u64 = 1_000;

/// Health, per mille, under which a member leaves between fights, and at or
/// over which a unit joins.
pub(super) const WOUNDED: u32 = 350;
pub(super) const FIT: u32 = 500;

const GATHER_TICKS: u64 = 1_200;
const TRAVEL_TICKS: u64 = 3_600;
/// Ticks an attack's fight goes on without progress before it ends.
const ENGAGE_TICKS: u64 = 3_600;
const WITHDRAW_TICKS: u64 = 1_200;
const RECOVER_TICKS: u64 = 1_200;

/// Scrap of known defense around a target that Veteran and Prime weigh like
/// one tile of distance when choosing what to attack: a difficulty limit on
/// how well a seat finds the soft target.
const GUARD_PER_TILE: u64 = 10;

/// Ticks an attack's `phase` should end within.
pub(super) fn timeout(phase: AttackPhase) -> u64 {
    match phase {
        AttackPhase::Gather => GATHER_TICKS,
        AttackPhase::Advance | AttackPhase::Stage | AttackPhase::Travel => TRAVEL_TICKS,
        AttackPhase::Engage { .. } => ENGAGE_TICKS,
        AttackPhase::Withdraw => WITHDRAW_TICKS,
        AttackPhase::Recover => RECOVER_TICKS,
    }
}

/// A building to attack and where the army goes to reach it.
#[derive(Clone, Copy)]
struct Target {
    owner: PlayerId,
    building: BuildingKind,
    anchor: TilePos,
    approach: TilePos,
    score: u64,
}

impl Target {
    fn objective(self) -> Objective {
        Objective {
            owner: self.owner,
            building: self.building,
            anchor: self.anchor,
        }
    }
}

/// What one decision knows about attacking.
struct Plan<'a> {
    observation: &'a ObservationData,
    map: &'a MapModel,
    frame: HomeFrame,
    memory: &'a Memory,
    minimum: u64,
    margin: u64,
    /// Per mille of its strength the enemies around it must reach before it
    /// withdraws.
    retreat: u64,
    difficulty: BotDifficulty,
    /// Per mille of the enemy's known strength the seat believes it faces
    /// this decision.
    misjudge: u64,
    /// Idle free Sappers.
    sappers: Vec<&'a UnitObs>,
    /// Idle free breachers.
    breachers: Vec<&'a UnitObs>,
    /// Free point defenders fit to walk with an army.
    screens: Vec<&'a UnitObs>,
    /// The enemy to go after first, when there are several.
    rival: Option<PlayerId>,
    /// Targets another attack holds or this decision gave up on.
    held: Vec<Objective>,
    /// Where the decision keeps [`Targets`] once a plan works them out.
    targets: &'a OnceCell<Targets>,
}

/// The targets an attack could go after, worked out once a decision for
/// every plan that asks: the known enemy buildings and the hostile starts
/// the army can reach. Whether a start is presumed held is asked at each
/// choice, since scouting later in the decision may see it.
pub(super) struct Targets {
    known: Vec<Target>,
    starts: Vec<Target>,
}

impl Mission {
    /// Moves an attack to `phase` against `target` from `now`, sending its
    /// members to `goal` when one is given.
    fn attack_phase(
        &mut self,
        target: Target,
        phase: AttackPhase,
        now: u64,
        goal: Option<TilePos>,
    ) {
        self.task = Task::Attack {
            target: target.objective(),
            phase,
        };
        self.since = now;
        if let Some(goal) = goal {
            self.goal = goal;
        }
    }
}

impl Missions {
    /// Advances the attacks under way, then launches more while the free
    /// army beyond the home reserve can beat the known army it would meet at
    /// a target. Returns the targets given up on.
    pub(crate) fn attack(
        &mut self,
        observation: &ObservationData,
        map: &MapModel,
        profile: &ResolvedProfile,
        memory: &Memory,
        scratch: &Scratch,
        ledger: &mut Ledger,
    ) -> Vec<(BuildingKind, TilePos)> {
        let now = observation.tick;
        let attacking: fn(&Task) -> bool = |task| matches!(task, Task::Attack { .. });
        let mut plan = Plan::new(observation, map, profile, memory, scratch);
        // Attacks under way are judged at the margin the wait has earned too,
        // so an army launched at a lowered margin is not held at home again
        // or turned back by the full one before it reaches the fight.
        let full = plan.margin;
        let step = wait_step(observation, map, profile.difficulty);
        // A withdrawal turns to regrouping within the decision that advances
        // it, so it is read before the attacks advance.
        let withdrew = self.list.iter().any(|mission| {
            matches!(
                mission.task,
                Task::Attack {
                    phase: AttackPhase::Withdraw,
                    ..
                }
            )
        });
        plan.margin = self.earned(full, (now, step));
        let mut given_up: Vec<Objective> = Vec::new();
        for id in self.ids(attacking) {
            let Some(index) = self.index_of(id) else {
                continue;
            };
            let fit = self.refresh(&mut plan, scratch, ledger);
            plan.held = self.held(attacking, Some(id), &given_up);
            if let Some(failed) = self.advance(index, &plan, &fit, ledger) {
                given_up.push(failed);
            }
            if let Some(mission) = self.list.iter().find(|mission| mission.id == id)
                && let Task::Attack { phase, .. } = mission.task
                && afield(phase)
            {
                keep_screens(&plan, mission, ledger);
            }
        }

        let mut fit = self.refresh(&mut plan, scratch, ledger);
        let free: u64 = fit.iter().map(|unit| value(unit)).sum();
        let mut producers = observation
            .my_buildings
            .iter()
            .zip(&observation.my_queues)
            .filter(|(building, _)| crate::investments::built_producer(building))
            .peekable();
        let idle = producers.peek().is_some() && producers.all(|(_, queue)| queue.is_empty());
        // The wait holds through an attack's fight and its regrouping, so the
        // margin it earned still judges whether it goes on; a withdrawal
        // ends it, and the next attack must earn its margin again.
        let phases = self.list.iter().filter_map(|mission| match mission.task {
            Task::Attack { phase, .. } => Some(phase),
            _ => None,
        });
        let withdrawing = withdrew || phases.clone().any(|phase| phase == AttackPhase::Withdraw);
        let underway = phases.clone().any(|phase| phase != AttackPhase::Withdraw);
        if withdrawing {
            self.waiting = None;
        } else if free >= plan.minimum || idle || underway {
            self.waiting.get_or_insert(super::Wait {
                since: now,
                margin: full,
            });
        } else {
            self.waiting = None;
        }
        plan.margin = self.earned(full, (now, step));
        if let Some(wait) = &mut self.waiting {
            wait.margin = plan.margin;
        }
        loop {
            plan.held = self.held(attacking, None, &given_up);
            if !self.launch(&plan, &fit, ledger) {
                break;
            }
            fit = self.refresh(&mut plan, scratch, ledger);
        }
        given_up
            .into_iter()
            .map(|target| (target.building, target.anchor))
            .collect()
    }

    /// Sappers the seat's attacks want: one for each known enemy defense
    /// around the targets of attacks under way and around the best target no
    /// attack holds yet.
    pub(crate) fn sappers_wanted(
        &self,
        observation: &ObservationData,
        map: &MapModel,
        profile: &ResolvedProfile,
        memory: &Memory,
        scratch: &Scratch,
    ) -> usize {
        let attacking: fn(&Task) -> bool = |task| matches!(task, Task::Attack { .. });
        let held = self.held(attacking, None, &[]);
        let plan = Plan {
            held: held.clone(),
            ..Plan::new(observation, map, profile, memory, scratch)
        };
        // Remembered buildings share one id, so a defense is told apart by
        // where it stands.
        let mut defenses: Vec<_> = held
            .iter()
            .filter_map(|target| plan.target(target.owner, target.building, target.anchor))
            .chain(plan.best(None))
            .flat_map(|target| {
                plan.defenses(target)
                    .map(|building| (building.player, building.kind, building.anchor))
            })
            .collect();
        defenses.sort_unstable();
        defenses.dedup();
        defenses.len()
    }

    /// The free army beyond the home reserve fit to fight, empty gunships
    /// among it while ground reaches the enemy, farthest from home first, and
    /// the idle free Sappers and fit point defenders into `plan`, as earlier
    /// missions of this decision left them.
    fn refresh<'a>(
        &self,
        plan: &mut Plan<'a>,
        scratch: &Scratch,
        ledger: &Ledger,
    ) -> Vec<&'a UnitObs> {
        let (observation, map) = (plan.observation, plan.map);
        let free: Vec<&UnitObs> = self
            .free(observation, ledger)
            .into_iter()
            .filter_map(|id| mine(observation, id))
            .collect();
        plan.sappers = free
            .iter()
            .copied()
            .filter(|unit| unit.kind == UnitKind::Sapper && unit.idle)
            .collect();
        plan.breachers = free
            .iter()
            .copied()
            .filter(|unit| breacher(unit.kind) && unit.idle)
            .collect();
        plan.screens = free
            .iter()
            .copied()
            .filter(|unit| screens(unit) && healthy(unit, FIT))
            .collect();
        // An empty gunship fights with the army while ground reaches the
        // enemy; a seat that can only lift keeps it to lead its lifts.
        let fit: Vec<&UnitObs> = free
            .iter()
            .copied()
            .filter(|unit| {
                eligible(unit, FIT)
                    || (!scratch.severed
                        && crate::gunship::gunship(unit.kind)
                        && unit.cargo == 0
                        && healthy(unit, FIT))
            })
            .collect();
        self.spare(observation, map, &scratch.reserve)
            .outermost(map, scratch.frame, fit)
    }

    /// Launches an attack on the best target when the free army can beat the
    /// known army it would meet. While the best is out of its reach, a seat
    /// that falls back goes after the best target its army can beat at the
    /// full margin instead. A seat that concentrates sends the whole
    /// free army and launches none while another is under way, so one army
    /// hits together rather than several that each meet the enemy alone;
    /// units freed later join it when it regroups. Returns whether one
    /// launched.
    fn launch(&mut self, plan: &Plan<'_>, fit: &[&UnitObs], ledger: &mut Ledger) -> bool {
        let attacking = self
            .list
            .iter()
            .any(|mission| matches!(mission.task, Task::Attack { .. }));
        let concentrated = concentrates(plan.difficulty);
        if (attacking && concentrated) || self.list.len() >= MISSION_CAP {
            return false;
        }
        let Some(mut target) = plan.best(None) else {
            return false;
        };
        let mut fallback = None;
        if falls_back(plan.difficulty) && !plan.affords(target, fit, &[]) {
            let Some((beatable, need)) = plan.affordable(target, fit) else {
                return false;
            };
            target = beatable;
            fallback = Some(need);
        }
        let Some(rally) = plan.rally(target.owner) else {
            return false;
        };
        let component = plan.map.component(target.approach);
        let breachers = plan.breachers(component, UNIT_CAP);
        let fit: Vec<&UnitObs> = fit
            .iter()
            .copied()
            .filter(|unit| reaches(plan.map, unit, component))
            .collect();
        let own = striking_mix(fit.iter().copied());
        let (needed, strength) = plan.weighed_need(
            target,
            breaching(plan.observation, &breachers),
            plan.margin,
            &own,
        );
        let need = fallback.unwrap_or(needed);
        if strength < need {
            return false;
        }
        let taken = if concentrated { u64::MAX } else { need };
        let mut recruits = recruit_by(
            plan.frame,
            &fit,
            rally,
            taken,
            UNIT_CAP,
            plan.worth_against(target),
        );
        if recruits.is_empty() {
            return false;
        }
        // The need was weighed against every fit unit; the nearest few may
        // trade worse, so it is weighed again against those and they grow
        // once to it.
        if !concentrated && fallback.is_none() {
            let taken_mix =
                striking_mix(recruits.iter().filter_map(|id| mine(plan.observation, *id)));
            let (again, _) = plan.weighed_need(
                target,
                breaching(plan.observation, &breachers),
                plan.margin,
                &taken_mix,
            );
            if again > need {
                recruits = recruit_by(
                    plan.frame,
                    &fit,
                    rally,
                    again,
                    UNIT_CAP,
                    plan.worth_against(target),
                );
            }
        }
        for breacher in breachers {
            if recruits.len() < UNIT_CAP {
                insert(&mut recruits, breacher);
            }
        }
        recruits = plan.with_screens(recruits, rally, component, UNIT_CAP);
        if !ledger.order(hunt(recruits.clone(), rally)) {
            return false;
        }
        // The trace compares what was sent with the army and guns the need
        // counted, each weighed against the other.
        let sent = striking_mix(recruits.iter().filter_map(|id| mine(plan.observation, *id)));
        let (mut defense, buildings) = plan.met(target);
        defense.extend(buildings);
        ledger.launched(super::Launch {
            mission: self.next,
            kind: Task::Attack {
                target: target.objective(),
                phase: AttackPhase::Gather,
            }
            .kind(),
            defense: weigh(&defense, &sent),
            margin: plan.margin,
            need,
            sent: weigh(&sent, &defense),
            units: recruits.clone(),
        });
        self.list.push(Mission {
            id: self.next,
            since: plan.observation.tick,
            units: recruits,
            goal: rally,
            task: Task::Attack {
                target: target.objective(),
                phase: AttackPhase::Gather,
            },
        });
        self.next += 1;
        true
    }

    /// Moves the attack at `index` through its phases. Returns the target
    /// when the attack gave up on it.
    fn advance(
        &mut self,
        index: usize,
        plan: &Plan<'_>,
        fit: &[&UnitObs],
        ledger: &mut Ledger,
    ) -> Option<Objective> {
        let observation = plan.observation;
        let now = observation.tick;
        let mission = &self.list[index];
        let id = mission.id;
        let Task::Attack {
            target:
                Objective {
                    owner,
                    building,
                    anchor,
                },
            phase,
        } = mission.task
        else {
            unreachable!("the attack mission's task");
        };
        let rally = plan.rally(owner)?;
        let engaged = matches!(phase, AttackPhase::Engage { .. });
        let regrouping = matches!(phase, AttackPhase::Gather | AttackPhase::Recover);

        if !engaged {
            let wounded: Vec<UnitId> = mission
                .units
                .iter()
                .copied()
                .filter(|id| {
                    // A machine nothing at home mends stays with the attack.
                    mine(observation, *id).is_some_and(|unit| {
                        !healthy(unit, WOUNDED) && unit.kind.stats().repairable()
                    })
                })
                .collect();
            if !wounded.is_empty() && ledger.order(run(wounded.clone(), rally)) {
                self.release(&wounded);
            }
        }
        let index = self.index_of(id)?;

        let current = plan.target(owner, building, anchor);
        let target = if regrouping {
            let current = current.filter(|current| {
                plan.present(current.objective())
                    && !plan.memory.abandoned(building, anchor, observation.tick)
            });
            match (current, plan.best(None)) {
                (Some(current), Some(best)) if best.score * 4 < current.score * 5 => Some(current),
                // A seat that fell back holds its target while the best
                // stays out of the army's reach.
                (Some(current), Some(best))
                    if falls_back(plan.difficulty)
                        && !plan.affords(best, fit, &self.list[index].units) =>
                {
                    Some(current)
                }
                (_, best) => best,
            }
        } else {
            current
        };
        let Some(target) = target else {
            self.list.remove(index);
            return None;
        };
        let component = plan.map.component(target.approach);
        let mission = &mut self.list[index];
        let breach = breaching(observation, &mission.units);
        mission.task = Task::Attack {
            target: target.objective(),
            phase,
        };
        let (members, stranded) = fighters(observation, &mission.units);
        if stranded {
            if ledger.order(run(mission.units.clone(), rally)) {
                self.list.remove(index);
            }
            return None;
        }
        let all_idle = members
            .iter()
            .filter(|unit| unit.kind != UnitKind::Sapper && !breacher(unit.kind))
            .all(|unit| unit.idle);
        let age = now - mission.since;

        let given_up = match phase {
            AttackPhase::Gather | AttackPhase::Recover => {
                let room = UNIT_CAP - mission.units.len();
                let fit: Vec<&UnitObs> = fit
                    .iter()
                    .copied()
                    .filter(|unit| reaches(plan.map, unit, component))
                    .collect();
                let own = striking_mix(members.iter().copied());
                // The whole free army joins while it regroups, or only what
                // the attack still lacks at a seat that attacks piecemeal.
                let (taken, ready) = if concentrates(plan.difficulty) {
                    let ready = plan.meets(&own, target, breach, plan.margin);
                    (u64::MAX, ready)
                } else {
                    let (need, strength) = plan.weighed_need(target, breach, plan.margin, &own);
                    (need.saturating_sub(strength), strength >= need)
                };
                let recruits = recruit_by(
                    plan.frame,
                    &fit,
                    rally,
                    taken,
                    room,
                    plan.worth_against(target),
                );
                let joining = plan.with_screens(recruits.clone(), rally, component, room);
                let ordered = !joining.is_empty() && ledger.order(hunt(joining.clone(), rally));
                if ordered {
                    for id in &joining {
                        insert(&mut mission.units, *id);
                    }
                }
                let recruited = ordered && !recruits.is_empty();
                plan.join_support(mission, &members, (target, rally, component), ledger);
                // Recruits still on their way go along once the time to
                // regroup is up, or a steady stream of new units would hold
                // the army at home.
                if ready && (age >= timeout(phase) || (all_idle && !recruited)) {
                    // A seat that stages stops short of the known
                    // defenses on the way, so the army goes in together
                    // rather than as a column.
                    let (next, goal) = match staging(plan.difficulty)
                        .and_then(|_| plan.stage(target, &[], UNREACHABLE))
                    {
                        Some(stage) => (AttackPhase::Advance, stage),
                        None => (AttackPhase::Travel, target.approach),
                    };
                    let order = if next == AttackPhase::Travel {
                        set_out(plan.difficulty, mission.units.clone(), goal)
                    } else {
                        hunt(mission.units.clone(), goal)
                    };
                    if ledger.order(order) {
                        mission.attack_phase(target, next, now, Some(goal));
                    }
                } else if age >= timeout(phase) {
                    self.list.remove(index);
                }
                None
            }
            AttackPhase::Advance | AttackPhase::Stage => stage_on(
                plan,
                mission,
                (target, rally),
                &members,
                breach,
                all_idle,
                ledger,
            ),
            AttackPhase::Travel => travel_on(
                observation,
                mission,
                (target, rally),
                (&members, all_idle, marches(plan.difficulty)),
                ledger,
            ),
            AttackPhase::Engage { .. } => {
                engage_on(plan, mission, (target, rally), &members, all_idle, ledger)
            }
            AttackPhase::Withdraw => {
                if all_idle || age >= WITHDRAW_TICKS {
                    mission.attack_phase(target, AttackPhase::Recover, now, None);
                }
                None
            }
        };
        // Units freed since the attack left join it where it is rather than
        // waiting at home for it to regroup, unless this decision pulled it
        // back or sent it on: they would only be turned around. A staging
        // army takes none: they would keep it waiting for them, and wait
        // at home for the next attack instead.
        if reinforces(plan.difficulty)
            && matches!(phase, AttackPhase::Travel | AttackPhase::Engage { .. })
            && let Some(mission) = self.list.get_mut(index).filter(|mission| mission.id == id)
            && let Task::Attack {
                target: held,
                phase: AttackPhase::Travel | AttackPhase::Engage { .. },
            } = mission.task
            && held == target.objective()
        {
            let mut fit: Vec<&UnitObs> = fit
                .iter()
                .copied()
                .filter(|unit| reaches(plan.map, unit, component))
                .collect();
            // Aircraft the anti-air around the army outweighs would only be
            // sent home again.
            let joined: Vec<&UnitObs> = mission
                .units
                .iter()
                .filter_map(|id| mine(observation, *id))
                .chain(fit.iter().copied())
                .collect();
            if !plan.outflown(&joined).is_empty() {
                fit.retain(|unit| unit.kind.stats().domain != Domain::Air);
            }
            let room = UNIT_CAP - mission.units.len();
            let recruits = plan.with_screens(
                recruit(plan.frame, &fit, target.approach, u64::MAX, room),
                target.approach,
                component,
                room,
            );
            let sent = !recruits.is_empty()
                && if marches(plan.difficulty) {
                    join(
                        observation,
                        plan.frame,
                        mission,
                        (&recruits, target.approach),
                        ledger,
                    )
                } else {
                    ledger.order(hunt(recruits.clone(), target.approach))
                };
            if sent {
                for id in recruits {
                    insert(&mut mission.units, id);
                }
            }
        }
        given_up
    }
}

/// Sends `recruits` to the army of `mission` and on with it to `goal`: an
/// advance to the member nearest the middle of its fighting body, then a
/// hunt queued on to the goal, so they meet the army rather than the enemy
/// past it. On the ground, the body is its ground members, which aircraft
/// can hover where no recruit walks. With no body, a hunt to the goal; with
/// room for fewer than both orders, nothing, until the next decision.
fn join(
    observation: &ObservationData,
    frame: HomeFrame,
    mission: &Mission,
    (recruits, goal): (&[UnitId], TilePos),
    ledger: &mut Ledger,
) -> bool {
    let mut body: Vec<&UnitObs> = mission
        .units
        .iter()
        .filter_map(|id| mine(observation, *id))
        .filter(|unit| unit.kind != UnitKind::Sapper && !breacher(unit.kind) && !screens(unit))
        .collect();
    if body
        .iter()
        .any(|unit| unit.kind.stats().domain == Domain::Ground)
    {
        body.retain(|unit| unit.kind.stats().domain == Domain::Ground);
    }
    join_body(frame, &body, (recruits, goal), ledger)
}

/// Sends `recruits` to `body`, a force already on its way or at its fight,
/// and on with it to `goal`: an advance to the member of `body` nearest its
/// middle, then a hunt queued on to the goal. With no body, a hunt to the
/// goal; with room for fewer than both orders, nothing.
pub(super) fn join_body(
    frame: HomeFrame,
    body: &[&UnitObs],
    (recruits, goal): (&[UnitId], TilePos),
    ledger: &mut Ledger,
) -> bool {
    let Some(middle) = middle_of(frame, body, goal) else {
        return ledger.order(hunt(recruits.to_vec(), goal));
    };
    ledger.room() >= 2
        && ledger.order(Command::Advance {
            units: recruits.to_vec(),
            goal: middle.tile,
            queue: false,
        })
        && ledger.order(Command::Hunt {
            units: recruits.to_vec(),
            goal,
            queue: true,
        })
}

/// Moves a travelling attack on: it engages on arriving or meeting the
/// enemy, and turns home when its army stands idle short of the target or
/// its time is up. Returns the target when it gave up on it. An army that
/// `marching` advanced on its way in hunts as one once it meets the enemy,
/// and engages only once that order is given.
fn travel_on(
    observation: &ObservationData,
    mission: &mut Mission,
    (target, rally): (Target, TilePos),
    (members, all_idle, marching): (&[&UnitObs], bool, bool),
    ledger: &mut Ledger,
) -> Option<Objective> {
    let now = observation.tick;
    let arrived = members
        .iter()
        .any(|unit| unit.tile.chebyshev(target.approach) <= CONTACT_TILES);
    if arrived || contact(observation, members) {
        if marching && !ledger.order(hunt(attackers(observation, mission), target.approach)) {
            return None;
        }
        let engage = AttackPhase::Engage(Fight::new(now));
        mission.attack_phase(target, engage, now, None);
        return None;
    }
    if (all_idle || now - mission.since >= TRAVEL_TICKS)
        && ledger.order(run(mission.units.clone(), rally))
    {
        mission.attack_phase(target, AttackPhase::Recover, now, Some(rally));
        return Some(target.objective());
    }
    None
}

/// Moves a fighting attack on: its idle Sappers and breachers cut the
/// nearest defense; it withdraws from a losing fight, sends home only the
/// aircraft that anti-air alone outweighs, starts the fight's time again
/// while it makes progress, pushes on to the next target while strong
/// enough, and otherwise turns home. Returns the target when it gave
/// up on it.
fn engage_on(
    plan: &Plan<'_>,
    mission: &mut Mission,
    (target, rally): (Target, TilePos),
    members: &[&UnitObs],
    all_idle: bool,
    ledger: &mut Ledger,
) -> Option<Objective> {
    let observation = plan.observation;
    let now = observation.tick;
    // Sappers sent at a defense keep that order whatever the rest
    // of the army is told next.
    // Breachers, too, cut the nearest defense when idle, and stay
    // at their work while the rest of the army fights or moves
    // on to another target.
    let mut blasting = Vec::new();
    for sapper in members
        .iter()
        .filter(|unit| (unit.kind == UnitKind::Sapper || breacher(unit.kind)) && unit.idle)
    {
        if let Some(defense) = plan.nearest_defense(target, sapper)
            && ledger.order(blast(vec![sapper.id], aim(defense)))
        {
            blasting.push(sapper.id);
        }
    }
    let army: Vec<UnitId> = mission
        .units
        .iter()
        .copied()
        .filter(|id| {
            !blasting.contains(id) && mine(observation, *id).is_none_or(|unit| !breacher(unit.kind))
        })
        .collect();
    // Breachers leave with the army when it turns home: alone,
    // the defense they were cutting kills them.
    let leaving: Vec<UnitId> = mission
        .units
        .iter()
        .copied()
        .filter(|id| {
            !blasting.contains(id) || mine(observation, *id).is_some_and(|unit| breacher(unit.kind))
        })
        .collect();
    let outflown = plan.outflown(members);
    if plan.outweighs(members, &outflown) {
        if super::withdraw(observation, &leaving, rally, ledger) {
            mission.attack_phase(target, AttackPhase::Withdraw, now, Some(rally));
            return Some(target.objective());
        }
        return None;
    }
    if peel(mission, &outflown, rally, ledger) {
        return None;
    }
    let goal = mission.goal;
    let Some(fight) = mission.task.fight_mut() else {
        unreachable!("an engaged attack's fight");
    };
    let going = fight.advance(
        observation,
        members,
        Some(target.objective().owner),
        ENGAGE_TICKS,
    );
    let standing = standing(observation, target.objective());
    // A front falls back onto the army only while the fight goes on at a
    // target still standing: the fight's time and a target seen gone still
    // end the attack.
    if going && standing && plan.fall_back(members, goal, ledger) {
        return None;
    }
    // A target seen gone ends the attack on it at once: waiting for every
    // member to idle, or for the fight's progress to stall, never ends with
    // a large army, since some member is always busy and damage anywhere
    // counts as progress. A volley under way finishes first. Only the
    // members the order moves count: a Sapper on its way to a charge keeps
    // that order, and units sitting out orders stay.
    let onward_army: Vec<&UnitObs> = members
        .iter()
        .copied()
        .filter(|unit| {
            army.contains(&unit.id)
                && !ledger.stuck(unit.id)
                && (unit.kind != UnitKind::Sapper || unit.idle)
        })
        .collect();
    let onward = plan.best(Some(target)).filter(|next| {
        !standing
            && fight.focus.is_none()
            && plan.meets(
                &striking_mix(onward_army.iter().copied()),
                *next,
                breaching(observation, &mission.units),
                plan.margin,
            )
    });
    if let Some(next) = onward {
        let movers = onward_army.iter().map(|unit| unit.id).collect();
        if ledger.order(set_out(plan.difficulty, movers, next.approach)) {
            mission.attack_phase(next, AttackPhase::Travel, now, Some(next.approach));
        }
        return None;
    }
    if !all_idle && going {
        return None;
    }
    // An army that cleared everything in reach short of its target, such as
    // a line in front of a base, goes on to the target it still knows of
    // instead of counting the attack as failed. The fight's time still
    // bounds it.
    if all_idle
        && standing
        && going
        && let Some(building) = known(observation, target.objective())
    {
        let shooters: Vec<UnitId> = members
            .iter()
            .filter(|unit| {
                unit.kind != UnitKind::Sapper && !breacher(unit.kind) && hits(unit, Domain::Ground)
            })
            .map(|unit| unit.id)
            .collect();
        if !shooters.is_empty() && ledger.order(blast(shooters, aim(building))) {
            return None;
        }
    }
    let next = plan.best(Some(target)).filter(|next| {
        !standing
            && plan.meets(
                &striking_mix(members.iter().copied()),
                *next,
                breaching(observation, &mission.units),
                plan.margin,
            )
    });
    if let Some(next) = next {
        if ledger.order(set_out(plan.difficulty, army, next.approach)) {
            mission.attack_phase(next, AttackPhase::Travel, now, Some(next.approach));
        }
        return None;
    }
    if ledger.order(run(leaving, rally)) {
        mission.attack_phase(target, AttackPhase::Recover, now, Some(rally));
        if standing {
            return Some(target.objective());
        }
    }
    None
}

/// Whether an attack in `phase` has left home: on its way, staging or
/// fighting.
fn afield(phase: AttackPhase) -> bool {
    matches!(
        phase,
        AttackPhase::Advance
            | AttackPhase::Stage
            | AttackPhase::Travel
            | AttackPhase::Engage { .. }
    )
}

/// Moves a staging attack on: it goes in once enough of it has gathered or
/// none of the rest is still on its way, with strength enough; falls back
/// out of reach when shelled where it gathers; withdraws from a losing
/// fight, sending home only the aircraft that anti-air alone outweighs; and
/// turns home when it cannot reach its staging spot or is too
/// weak to go in.
/// Returns the target when it gave up on it.
fn stage_on(
    plan: &Plan<'_>,
    mission: &mut Mission,
    (target, rally): (Target, TilePos),
    members: &[&UnitObs],
    breach: u64,
    all_idle: bool,
    ledger: &mut Ledger,
) -> Option<Objective> {
    let observation = plan.observation;
    let now = observation.tick;
    let age = now - mission.since;
    let advancing = matches!(
        mission.task,
        Task::Attack {
            phase: AttackPhase::Advance,
            ..
        }
    );
    let stage = mission.goal;
    let there = |unit: &UnitObs| unit.tile.chebyshev(stage) <= STAGE_TILES;
    // Sappers wait at the staging spot until the fight begins and never
    // hold the army up; breachers count toward no share of it.
    let movers: Vec<&UnitObs> = members
        .iter()
        .copied()
        .filter(|unit| unit.kind != UnitKind::Sapper && !breacher(unit.kind))
        .collect();
    let outflown = plan.outflown(members);
    if plan.outweighs(members, &outflown) {
        if super::withdraw(observation, &mission.units, rally, ledger) {
            mission.attack_phase(target, AttackPhase::Withdraw, now, Some(rally));
            return Some(target.objective());
        }
        return None;
    }
    if peel(mission, &outflown, rally, ledger) {
        return None;
    }
    let share = staging(plan.difficulty).unwrap_or_default();
    // Shelled where it gathers before it can win, the army
    // falls back out of the guns' reach and gathers there;
    // members only passing through fire go on.
    // A breacher sent ahead stands more than `STAGE_SPACE` tiles farther from
    // home than the spot.
    let far = plan.map.distance(observation.me, stage);
    let ahead = |unit: &UnitObs| {
        let away = plan.map.distance(observation.me, unit.tile);
        breacher(unit.kind)
            && away != UNREACHABLE
            && i32::from(away) > i32::from(far) + 10 * STAGE_SPACE
    };
    let behind: Vec<&UnitObs> = members
        .iter()
        .copied()
        .filter(|unit| !ahead(unit))
        .collect();
    let shells = shelled(observation, &behind);
    if shells
        .iter()
        .any(|(impact, reach)| stage.chebyshev(*impact) < reach + STAGE_SPACE)
    {
        let back = plan.stage(target, &shells, plan.map.distance(observation.me, stage));
        let (next, goal) = match back {
            Some(back) => (AttackPhase::Advance, back),
            None => (AttackPhase::Recover, rally),
        };
        if ledger.order(run(mission.units.clone(), goal)) {
            mission.attack_phase(target, next, now, Some(goal));
        }
        return None;
    }
    if advancing {
        if members.iter().any(|unit| there(unit)) {
            // The walk's clock keeps running while the army gathers.
            mission.attack_phase(target, AttackPhase::Stage, mission.since, None);
        } else if (all_idle || age >= TRAVEL_TICKS)
            && ledger.order(run(mission.units.clone(), rally))
        {
            mission.attack_phase(target, AttackPhase::Recover, now, Some(rally));
            return Some(target.objective());
        }
        return None;
    }
    // Breachers sent ahead draw the guns' fire; the rest follow once each
    // is under it or has stopped.
    let leading = members.iter().any(|unit| ahead(unit));
    let ready = if leading {
        !members.iter().any(|unit| {
            ahead(unit)
                && !fortified(observation, unit.tile)
                && !unit.idle
                && !ledger.stuck(unit.id)
                && !contact(observation, std::slice::from_ref(unit))
        })
    } else {
        let moving: u64 = movers.iter().map(|unit| value(unit)).sum();
        let near: u64 = movers
            .iter()
            .filter(|unit| there(unit))
            .map(|unit| value(unit))
            .sum();
        // What arrives first never goes in alone, even when it beats the
        // known army on paper: the known defense understates what it meets.
        // It waits for the rest while any of them still walks there; one
        // that is stuck, fighting or standing still holds no one up. A
        // breacher, slowest of all, is what breaks the defense open, so the
        // army waits for each one still walking there however much of it
        // has arrived.
        let walking = |unit: &&UnitObs| {
            !there(unit)
                && !unit.idle
                && !ledger.stuck(unit.id)
                && !contact(observation, std::slice::from_ref(unit))
        };
        let coming = movers.iter().any(walking);
        let breacher_coming = members
            .iter()
            .any(|unit| breacher(unit.kind) && walking(unit));
        !breacher_coming && (near * 1_000 >= moving * share || !coming)
    };
    // A walk past its time ends the wait as it ends any attack's travel.
    if !ready && age < TRAVEL_TICKS {
        return None;
    }
    // What the breachers drew out may leave the army short of what it needs.
    let enough = plan.meets(
        &striking_mix(members.iter().copied()),
        target,
        breach,
        plan.margin,
    );
    // Breachers at the spot go in first, the hull built to take the guns'
    // fire; one that cannot move on holds no one up.
    let leaders: Vec<UnitId> = members
        .iter()
        .filter(|unit| !leading && breacher(unit.kind) && there(unit) && !ledger.stuck(unit.id))
        .map(|unit| unit.id)
        .collect();
    if enough && !leaders.is_empty() && age < TRAVEL_TICKS {
        ledger.order(hunt(leaders, target.approach));
    } else if enough {
        push(observation, mission, (target, now, plan.difficulty), ledger);
    } else if ledger.order(run(mission.units.clone(), rally)) {
        mission.attack_phase(target, AttackPhase::Recover, now, Some(rally));
    }
    None
}

/// Sends a staged attack in: every member but its Sappers, which wait to be
/// sent at a defense once the fight begins.
fn push(
    observation: &ObservationData,
    mission: &mut Mission,
    (target, now, difficulty): (Target, u64, BotDifficulty),
    ledger: &mut Ledger,
) {
    let going = attackers(observation, mission);
    // Breachers plough through what stands in their way only on a hunt, so
    // a marching army's breachers hunt while the rest advance with it.
    let (breachers, rest): (Vec<UnitId>, Vec<UnitId>) = going.into_iter().partition(|id| {
        marches(difficulty) && mine(observation, *id).is_some_and(|unit| breacher(unit.kind))
    });
    if !breachers.is_empty() {
        // Both orders or neither: a breacher hunt alone would take the last
        // order every decision while the rest of the army stays staged.
        if !rest.is_empty() && ledger.room() < 2 {
            return;
        }
        ledger.order(hunt(breachers, target.approach));
    }
    if ledger.order(set_out(difficulty, rest, target.approach)) {
        mission.attack_phase(target, AttackPhase::Travel, now, Some(target.approach));
    }
}

/// The attack's members that go at its target: all but its Sappers, which
/// blast the defenses they reach on their own.
fn attackers(observation: &ObservationData, mission: &Mission) -> Vec<UnitId> {
    mission
        .units
        .iter()
        .copied()
        .filter(|id| mine(observation, *id).is_none_or(|unit| unit.kind != UnitKind::Sapper))
        .collect()
}

/// The order that sends `units` of a seat at `difficulty` on their way to
/// `goal`: an advance where the seat marches, so the army keeps its pace
/// together rather than each unit stopping for the first enemy it meets,
/// else a hunt.
fn set_out(difficulty: BotDifficulty, units: Vec<UnitId>, goal: TilePos) -> Command {
    if marches(difficulty) {
        Command::Advance {
            units,
            goal,
            queue: false,
        }
    } else {
        hunt(units, goal)
    }
}

/// Sends `aircraft` of the attack home and lets them go, the rest of the
/// army going on. Returns whether it did.
fn peel(mission: &mut Mission, aircraft: &[UnitId], rally: TilePos, ledger: &mut Ledger) -> bool {
    if aircraft.is_empty() || !ledger.order(run(aircraft.to_vec(), rally)) {
        return false;
    }
    mission.units.retain(|id| !aircraft.contains(id));
    true
}

/// Hostile shells landing among `members` from guns they are not already
/// fighting, each with how far from its impact the gun that fired it may
/// stand. A shell any visible enemy within contact of a member could have
/// fired belongs to a fight the army is in.
fn shelled(observation: &ObservationData, members: &[&UnitObs]) -> Vec<(TilePos, i32)> {
    let near = |tile: TilePos| {
        members
            .iter()
            .any(|unit| unit.tile.chebyshev(tile) <= CONTACT_TILES)
    };
    observation
        .incoming_shells
        .iter()
        .copied()
        .filter(|impact| {
            members
                .iter()
                .any(|unit| unit.tile.chebyshev(*impact) <= SHELLED_TILES)
                && !observation
                    .enemy_units
                    .iter()
                    .any(|enemy| near(enemy.tile) && lobs(enemy, *impact))
        })
        .map(|impact| (impact, gun_reach(observation, impact)))
        .collect()
}

/// Tiles from `impact` the gun that fired it may stand: the longest reach of
/// the visible enemies and known enemy buildings that could have fired it,
/// or, with none of them, the longest artillery reach, since the gun is out
/// of sight.
fn gun_reach(observation: &ObservationData, impact: TilePos) -> i32 {
    let units = observation
        .enemy_units
        .iter()
        .filter(|enemy| lobs(enemy, impact))
        .map(|enemy| crate::defenses::reach(enemy.kind).ceil().to_num::<i32>());
    let buildings = observation
        .enemy_buildings
        .iter()
        .filter(|building| battery(building, impact))
        .filter_map(ground_reach);
    units.chain(buildings).max().unwrap_or_else(|| {
        artillery().map_or(0, |(reach, _)| i32::try_from(reach).unwrap_or(i32::MAX))
    })
}

/// The member of `army` nearest its middle, ties broken toward `goal` by the
/// home frame, then by id.
fn middle_of<'b>(frame: HomeFrame, army: &[&'b UnitObs], goal: TilePos) -> Option<&'b UnitObs> {
    let count = i64::try_from(army.len()).unwrap_or(i64::MAX);
    let (sum_x, sum_y) = army.iter().fold((0_i64, 0_i64), |(x, y), unit| {
        (x + i64::from(unit.tile.x), y + i64::from(unit.tile.y))
    });
    // Distances to the middle are compared scaled by the member count, so
    // the middle never rounds onto one side of a mirrored army.
    army.iter().copied().min_by_key(|unit| {
        let dx = i64::from(unit.tile.x) * count - sum_x;
        let dy = i64::from(unit.tile.y) * count - sum_y;
        (
            dx * dx + dy * dy,
            frame.rank(doubled(goal), doubled(unit.tile)),
            unit.id,
        )
    })
}

/// Sends the attack's point defenders that have drifted from its army back
/// over it: to the fighting member nearest the army's middle, once a
/// defender stands farther from that member than half its reach, so the
/// middle of the army stays covered. The only per-unit movement the attack
/// gives beyond its phase orders.
fn keep_screens(plan: &Plan<'_>, mission: &Mission, ledger: &mut Ledger) {
    let members: Vec<&UnitObs> = mission
        .units
        .iter()
        .filter_map(|id| mine(plan.observation, *id))
        .collect();
    let fighting: Vec<&UnitObs> = members
        .iter()
        .copied()
        .filter(|unit| !screens(unit) && unit.kind != UnitKind::Sapper)
        .collect();
    let Some(middle) = middle_of(plan.frame, &fighting, mission.goal) else {
        return;
    };
    let drifted: Vec<UnitId> = members
        .iter()
        .filter(|unit| screens(unit))
        .filter(|unit| {
            let half = unit
                .kind
                .stats()
                .point_defense
                .map_or(Fx::ZERO, |defense| defense.radius / 2);
            let dx = Fx::from_num(unit.tile.x - middle.tile.x);
            let dy = Fx::from_num(unit.tile.y - middle.tile.y);
            dx * dx + dy * dy > half * half
        })
        .map(|unit| unit.id)
        .collect();
    if !drifted.is_empty() {
        ledger.order(run(drifted, middle.tile));
    }
}

impl<'a> Plan<'a> {
    /// What a decision knows about attacking, with no target held and no
    /// support counted yet.
    fn new(
        observation: &'a ObservationData,
        map: &'a MapModel,
        profile: &ResolvedProfile,
        memory: &'a Memory,
        scratch: &'a Scratch,
    ) -> Self {
        Self {
            observation,
            map,
            frame: scratch.frame,
            memory,
            minimum: minimum(profile.stance),
            margin: margin(profile.difficulty),
            retreat: outweighed(profile),
            difficulty: profile.difficulty,
            misjudge: misjudge(profile, observation.tick),
            sappers: Vec::new(),
            breachers: Vec::new(),
            screens: Vec::new(),
            rival: scratch.rival,
            held: Vec::new(),
            targets: &scratch.targets,
        }
    }

    /// This decision's [`Targets`].
    fn targets(&self) -> &'a Targets {
        self.targets.get_or_init(|| Targets {
            known: self
                .observation
                .enemy_buildings
                .iter()
                .filter_map(|building| self.target(building.player, building.kind, building.anchor))
                .collect(),
            starts: self
                .map
                .hostiles(self.observation.me)
                .filter_map(|owner| {
                    let anchor = self.map.start(owner)?;
                    self.target(owner, BuildingKind::Foundry, anchor)
                })
                .collect(),
        })
    }

    /// Those of `units` that can get to a target whose approach lies in
    /// `component`, nearest `from` first, at most `room`.
    fn nearest(
        &self,
        units: &[&UnitObs],
        from: (i64, i64),
        component: Option<u32>,
        room: usize,
    ) -> Vec<UnitId> {
        let mut near: Vec<&UnitObs> = units
            .iter()
            .copied()
            .filter(|unit| reaches(self.map, unit, component))
            .collect();
        near.sort_by_key(|unit| (self.frame.rank(from, doubled(unit.tile)), unit.id));
        near.iter().take(room).map(|unit| unit.id).collect()
    }

    /// `units` joined by the free point defenders nearest `rally` that can
    /// walk to a target whose approach lies in `component`, `room` units in
    /// all at most. The seat trains them in proportion to the enemy's known
    /// shellfire, so an attack takes every one it can.
    fn with_screens(
        &self,
        mut units: Vec<UnitId>,
        rally: TilePos,
        component: Option<u32>,
        room: usize,
    ) -> Vec<UnitId> {
        let room = room.saturating_sub(units.len());
        for screen in self.nearest(&self.screens, doubled(rally), component, room) {
            insert(&mut units, screen);
        }
        units
    }

    /// Idle free Sappers nearest `rally`, at most `room`, that can get to a
    /// target whose approach lies in `component`, when known enemy defenses
    /// that can hit ground stand around `target`.
    fn sappers(
        &self,
        target: Target,
        rally: TilePos,
        component: Option<u32>,
        room: usize,
    ) -> Vec<UnitId> {
        if self.defenses(target).next().is_none() {
            return Vec::new();
        }
        let mut ids = self.nearest(&self.sappers, doubled(rally), component, room);
        ids.sort_unstable();
        ids
    }

    /// Known enemy buildings around `target` that can hit ground.
    fn defenses(&self, target: Target) -> impl Iterator<Item = &'a BuildingObs> {
        let size = target.building.size();
        self.observation
            .enemy_buildings
            .iter()
            .filter(move |building| {
                building
                    .kind
                    .base_stats()
                    .weapons
                    .iter()
                    .any(|weapon| weapon.targets.ground)
                    && gap(target.anchor, size, building.anchor, building.kind.size())
                        < DEFENSE_TILES
            })
    }

    /// The known defense around `target` on `sapper`'s ground nearest it,
    /// else the target itself while the seat knows it.
    fn nearest_defense(&self, target: Target, sapper: &UnitObs) -> Option<&'a BuildingObs> {
        let from = doubled(sapper.tile);
        let ground = self.map.component(sapper.tile);
        self.defenses(target)
            .filter(|building| {
                ring(building.anchor, building.kind.size())
                    .any(|tile| ground.is_some() && self.map.component(tile) == ground)
            })
            .min_by_key(|building| {
                (
                    self.frame
                        .rank(from, footprint_centre(building.kind, building.anchor)),
                    building.id,
                )
            })
            .or_else(|| known(self.observation, target.objective()))
    }

    /// The best target other than `skip`, or `None`. Known enemy buildings
    /// come first; with none, hostile starts are presumed held unless seen
    /// empty lately. With several enemies, the rival's targets come first.
    fn best(&self, skip: Option<Target>) -> Option<Target> {
        let now = self.observation.tick;
        let differs = |target: &Target| {
            skip.is_none_or(|skip| {
                (skip.owner, skip.building, skip.anchor)
                    != (target.owner, target.building, target.anchor)
            })
        };
        let pick = |targets: &[Target]| {
            let open: Vec<Target> = targets
                .iter()
                .copied()
                .filter(differs)
                .filter(|target| !self.held.contains(&target.objective()))
                .filter(|target| !self.memory.abandoned(target.building, target.anchor, now))
                .collect();
            // The two lowest rungs go for the head: a Foundry whenever they
            // know one, whatever guards it.
            let head = matches!(
                self.difficulty,
                BotDifficulty::Scrapheap | BotDifficulty::Salvage
            ) && open
                .iter()
                .any(|target| target.building == BuildingKind::Foundry);
            open.into_iter()
                .filter(|target| !head || target.building == BuildingKind::Foundry)
                .max_by_key(|target| {
                    (
                        target.score,
                        std::cmp::Reverse(
                            self.frame.rank(self.frame.home, doubled(target.approach)),
                        ),
                    )
                })
        };
        let known = &self.targets().known;
        let starts: Vec<Target> = self
            .targets()
            .starts
            .iter()
            .copied()
            .filter(|target| presumed(self.observation, self.map, self.memory, target.objective()))
            .collect();
        let rival = |targets: &[Target]| -> Vec<Target> {
            targets
                .iter()
                .copied()
                .filter(|target| self.rival.is_none_or(|rival| target.owner == rival))
                .collect()
        };
        pick(&rival(known))
            .or_else(|| pick(&rival(&starts)))
            .or_else(|| pick(known))
            .or_else(|| pick(&starts))
    }

    /// `building` at `anchor` as a target, if the army can reach it.
    fn target(&self, owner: PlayerId, building: BuildingKind, anchor: TilePos) -> Option<Target> {
        let approach = approach(self.map, self.observation.me, self.frame, building, anchor)?;
        let tiles = u64::from(self.map.distance(self.observation.me, approach)) / 10;
        let score = match self.difficulty {
            // The upper rungs go after the weakest valuable target: known
            // defense around it counts like distance to cover.
            BotDifficulty::Veteran | BotDifficulty::Prime => {
                let guard = defense(self.observation, self.memory, approach);
                distant_worth(building, tiles + guard / GUARD_PER_TILE)
            }
            BotDifficulty::Scrapheap | BotDifficulty::Salvage | BotDifficulty::Standard => {
                distant_worth(building, tiles)
            }
        };
        Some(Target {
            owner,
            building,
            anchor,
            approach,
            score,
        })
    }

    /// Whether `objective` is still there to go after: a known enemy
    /// building, or a hostile start presumed held. A site out of sight
    /// reads as standing whether or not anything stands there.
    fn present(&self, objective: Objective) -> bool {
        if self.start(objective) {
            presumed(self.observation, self.map, self.memory, objective)
        } else {
            known(self.observation, objective).is_some()
        }
    }

    /// Whether `objective` is the Foundry presumed at its owner's start.
    fn start(&self, objective: Objective) -> bool {
        objective.building == BuildingKind::Foundry
            && self.map.start(objective.owner) == Some(objective.anchor)
    }

    /// Army strength the attack on `target` needs at `margin`: the known
    /// army it would meet, each enemy weighed by what it trades against
    /// `own`, the striking strength that would go, times the margin, and
    /// never under the stance minimum. What breachers bring against
    /// buildings, `breach`, answers the guarding buildings before the army
    /// has to. Above the lowest rung, the known defenses whose fire reaches
    /// the way there count with those around the target.
    fn need_at(&self, target: Target, breach: u64, margin: u64, own: &[(Piece, u64)]) -> u64 {
        self.weighed_need(target, breach, margin, own).0
    }

    /// [`need_at`](Self::need_at), and what `own` is worth against the army
    /// it would meet there.
    fn weighed_need(
        &self,
        target: Target,
        breach: u64,
        margin: u64,
        own: &[(Piece, u64)],
    ) -> (u64, u64) {
        let (units, buildings) = self.met(target);
        let need = self.scaled(weigh(&units, own), weigh(&buildings, own), breach, margin);
        let mut met = units;
        met.extend(buildings);
        (need, weigh(own, &met))
    }

    /// Whether `own`, the striking strength that would go, meets
    /// [`need_at`](Self::need_at) `margin`, each side weighed by what it
    /// trades against the other. The army met lies between counting none
    /// and all of the known defenses whose fire might reach the way there,
    /// so both sides' weights lie between those the bounds give, and the way
    /// is walked only when the bounds leave the answer open. An army under
    /// the stance minimum at its price meets none.
    fn meets(&self, own: &[(Piece, u64)], target: Target, breach: u64, margin: u64) -> bool {
        if priced(own) < self.minimum {
            return false;
        }
        let (units, sure, beyond) = self.opposing(target);
        let beyond: Vec<(Piece, u64)> = beyond.into_iter().map(gun).collect();
        let (low, high) = strength_bounds(own, &units, &sure, &beyond);
        let (units, sure) = (weigh(&units, own), weigh(&sure, own));
        if high < self.scaled(units, sure, breach, margin) {
            return false;
        }
        if low >= self.scaled(units, sure + weigh(&beyond, own), breach, margin) {
            return true;
        }
        let (need, strength) = self.weighed_need(target, breach, margin, own);
        strength >= need
    }

    /// The known army an attack on `target` would meet: the armed units, and
    /// the buildings that count, those whose fire reaches the way there
    /// among them.
    fn met(&self, target: Target) -> (Force, Force) {
        let (units, mut buildings, beyond) = self.opposing(target);
        if !beyond.is_empty() {
            let way = self.way(target);
            buildings.extend(
                beyond
                    .into_iter()
                    .filter(|building| covers(building, &way))
                    .map(gun),
            );
        }
        (units, buildings)
    }

    /// The known army an attack on `target` would meet, before breachers
    /// and the margin: the armed units, the buildings that count wherever
    /// the way runs, and above the lowest rung the other known defenses,
    /// which count where their fire reaches the way.
    fn opposing(&self, target: Target) -> (Force, Force, Vec<&'a BuildingObs>) {
        let (units, buildings) = opposed_mixes(
            self.observation,
            self.map,
            self.memory,
            (target.owner, &[target.approach]),
        );
        if !surveys(self.difficulty) {
            return (units, buildings, Vec::new());
        }
        let (guarding, beyond) = self.ground_defenses(target);
        (units, guarding.into_iter().map(gun).collect(), beyond)
    }

    /// The need for `units` and `buildings` of known army, less what
    /// breachers bring against the buildings, at `margin`, and never under
    /// the stance minimum.
    fn scaled(&self, units: u64, buildings: u64, breach: u64, margin: u64) -> u64 {
        ((units + buildings.saturating_sub(breach)) * self.misjudge / 1_000 * margin / 1_000)
            .max(self.minimum)
    }

    /// Whether the units of `fit` that reach `target`, with the `members`
    /// already gathered for it, meet its need, counting the free breachers
    /// that would join.
    fn affords(&self, target: Target, fit: &[&UnitObs], members: &[UnitId]) -> bool {
        let component = self.map.component(target.approach);
        let joining = self.breachers(component, UNIT_CAP);
        let breach = breaching(self.observation, members) + breaching(self.observation, &joining);
        let mut own = striking_mix(members.iter().filter_map(|id| mine(self.observation, *id)));
        own.extend(self.reaching(target, fit));
        self.meets(&own, target, breach, self.margin)
    }

    /// The best open known target other than `skip` whose need at the full
    /// margin the units of `fit` that reach it meet, with that need. With
    /// several enemies, only the rival's targets count.
    fn affordable(&self, skip: Target, fit: &[&UnitObs]) -> Option<(Target, u64)> {
        let now = self.observation.tick;
        if fit.iter().map(|unit| striking(unit)).sum::<u64>() < self.minimum {
            return None;
        }
        let mut known: Vec<Target> = self
            .targets()
            .known
            .iter()
            .copied()
            .filter(|target| target.objective() != skip.objective())
            .filter(|target| !self.held.contains(&target.objective()))
            .filter(|target| !self.memory.abandoned(target.building, target.anchor, now))
            .filter(|target| self.rival.is_none_or(|rival| target.owner == rival))
            .collect();
        known.sort_by_key(|target| {
            (
                Reverse(target.score),
                self.frame.rank(self.frame.home, doubled(target.approach)),
            )
        });
        let full = margin(self.difficulty);
        known.into_iter().find_map(|target| {
            let component = self.map.component(target.approach);
            let breachers = self.breachers(component, UNIT_CAP);
            let breach = breaching(self.observation, &breachers);
            let own = self.reaching(target, fit);
            self.meets(&own, target, breach, full)
                .then(|| (target, self.need_at(target, breach, full, &own)))
        })
    }

    /// The striking strength of those of `fit` that can reach `target`.
    fn reaching(&self, target: Target, fit: &[&UnitObs]) -> Vec<(Piece, u64)> {
        let component = self.map.component(target.approach);
        striking_mix(
            fit.iter()
                .copied()
                .filter(|unit| reaches(self.map, unit, component)),
        )
    }

    /// What one of `unit`'s kind adds against the army an attack on
    /// `target` would meet: its striking strength weighed by what it trades
    /// against them.
    fn worth_against(&self, target: Target) -> impl Fn(&UnitObs) -> u64 {
        let (mut met, buildings) = self.met(target);
        met.extend(buildings);
        move |unit: &UnitObs| striking(unit) * weight(Piece::Unit(unit.kind), &met) / 1_000
    }

    /// Known enemy buildings that fire on ground and guard `target`, or whose
    /// fire reaches `way` there.
    fn on_the_way(&self, target: Target, way: &Grid<u16>) -> Vec<&'a BuildingObs> {
        let (mut guarding, beyond) = self.ground_defenses(target);
        guarding.extend(beyond.into_iter().filter(|building| covers(building, way)));
        guarding
    }

    /// Known enemy buildings that fire on ground: those guarding `target`,
    /// and the rest.
    fn ground_defenses(&self, target: Target) -> (Vec<&'a BuildingObs>, Vec<&'a BuildingObs>) {
        self.observation
            .enemy_buildings
            .iter()
            .filter(|building| ground_reach(building).is_some())
            .partition(|building| guards(building, target.approach))
    }

    /// The walks from the seat's start to `target` that count as ways there:
    /// each tile's ground distance back to the approach, unreachable off
    /// them.
    fn way(&self, target: Target) -> Grid<u16> {
        self.map
            .corridor(self.observation.me, target.approach, ROUTE_SLACK)
    }

    /// Where an attack on `target` gathers before going in: the tile on the
    /// way nearest the target, nearer home than `within`, that stands short
    /// of where the first known defense's fire reaches the way, beyond the
    /// reach of every such defense and of the guns that fired `shells` by
    /// `STAGE_SPACE`, and that far from every known enemy building. Of tiles
    /// as near, the most direct walk wins, then the one nearest home. `None`
    /// while no known defense's fire reaches the way, or no tile qualifies.
    fn stage(&self, target: Target, shells: &[(TilePos, i32)], within: u16) -> Option<TilePos> {
        let me = self.observation.me;
        let way = self.way(target);
        // A site in sight cannot fire; a remembered one may have been
        // finished since it was seen.
        let guns: Vec<(&BuildingObs, i32)> = self
            .on_the_way(target, &way)
            .into_iter()
            .filter(|building| building.built || !building.seen)
            .filter_map(|building| Some((building, ground_reach(building)?)))
            .collect();
        let reached = |tile: TilePos, space: i32| {
            guns.iter().any(|(building, reach)| {
                gap(building.anchor, building.kind.size(), tile, (1, 1)) < reach + space
            })
        };
        let on_way: Vec<(TilePos, u16, u16)> = way
            .iter()
            .filter(|(_, back)| **back != UNREACHABLE)
            .map(|(tile, back)| (tile, self.map.distance(me, tile), *back))
            .collect();
        let first = on_way
            .iter()
            .copied()
            .filter(|(tile, _, _)| reached(*tile, 0))
            .map(|(_, ahead, _)| ahead)
            .min()?;
        on_way
            .into_iter()
            .filter(|(tile, ahead, _)| {
                *ahead < first.min(within)
                    && !reached(*tile, STAGE_SPACE)
                    && shells
                        .iter()
                        .all(|(impact, reach)| tile.chebyshev(*impact) >= reach + STAGE_SPACE)
                    && self.observation.enemy_buildings.iter().all(|building| {
                        gap(building.anchor, building.kind.size(), *tile, (1, 1)) >= STAGE_SPACE
                    })
            })
            .max_by_key(|(tile, ahead, back)| {
                (
                    *ahead,
                    Reverse(u32::from(*ahead) + u32::from(*back)),
                    Reverse(self.frame.rank(self.frame.home, doubled(*tile))),
                )
            })
            .map(|(tile, _, _)| tile)
    }

    /// Brings support to a regrouping attack on `target`: a Sapper for each
    /// known defense around it, and every free breacher that can get there.
    fn join_support(
        &self,
        mission: &mut Mission,
        members: &[&UnitObs],
        (target, rally, component): (Target, TilePos, Option<u32>),
        ledger: &mut Ledger,
    ) {
        let sapping = members
            .iter()
            .filter(|unit| unit.kind == UnitKind::Sapper)
            .count();
        let room = self
            .defenses(target)
            .count()
            .saturating_sub(sapping)
            .min(UNIT_CAP.saturating_sub(mission.units.len()));
        let sappers = self.sappers(target, rally, component, room);
        if !sappers.is_empty() && ledger.order(run(sappers.clone(), rally)) {
            for sapper in sappers {
                insert(&mut mission.units, sapper);
            }
        }
        let room = UNIT_CAP.saturating_sub(mission.units.len());
        let breachers: Vec<UnitId> = self
            .breachers(component, room)
            .into_iter()
            .filter(|id| !mission.units.contains(id))
            .collect();
        if !breachers.is_empty() && ledger.order(run(breachers.clone(), rally)) {
            for breacher in breachers {
                insert(&mut mission.units, breacher);
            }
        }
    }

    /// Idle free breachers, at most `room`, that can get to a target whose
    /// approach lies in `component`, nearest home first.
    fn breachers(&self, component: Option<u32>, room: usize) -> Vec<UnitId> {
        let mut ids = self.nearest(&self.breachers, self.frame.home, component, room);
        ids.sort_unstable();
        ids
    }

    /// What `fighters` bring, and what the armed enemies the seat knows of
    /// that can hit ground and a member within contact of them bring, each
    /// side weighed by what it trades against the other: remembered units by
    /// confidence, and known armed buildings by health, less what the
    /// breachers among `breaching` bring against them.
    fn weighed(
        &self,
        members: &[&UnitObs],
        breaching: &[&UnitObs],
        fighters: &[&UnitObs],
    ) -> (u64, u64) {
        let armed = self.armed(members);
        let own = striking_mix(fighters.iter().copied());
        let mut enemy = armed.units.clone();
        enemy.extend(armed.buildings.iter().copied());
        // Breachers answer the armed buildings first.
        let breach: u64 = breaching.iter().map(|unit| against_buildings(unit)).sum();
        let opposition = (weigh(&armed.units, &own)
            + weigh(&armed.buildings, &own).saturating_sub(breach))
            * self.misjudge
            / 1_000;
        (weigh(&own, &enemy), opposition)
    }

    /// The aircraft among `members` when the known enemies around the army
    /// that can hit only aircraft outweigh them, by the odds the seat gives
    /// a fight up at; else none. Launch never counts those guns, since they
    /// cannot stop the ground army, so they turn back only the aircraft.
    fn outflown(&self, members: &[&UnitObs]) -> Vec<UnitId> {
        let aircraft: Vec<&UnitObs> = members
            .iter()
            .copied()
            .filter(|unit| unit.kind.stats().domain == Domain::Air)
            .collect();
        let own: Vec<(Piece, u64)> = aircraft
            .iter()
            .filter(|unit| !unit.kind.stats().weapons.is_empty())
            .map(|unit| (Piece::Unit(unit.kind), value(unit)))
            .collect();
        let enemy = self.armed(members).aircraft;
        let strength = weigh(&own, &enemy);
        let anti_air = weigh(&enemy, &own) * self.misjudge / 1_000;
        if anti_air * 1_000 > strength * self.retreat {
            aircraft.iter().map(|unit| unit.id).collect()
        } else {
            Vec::new()
        }
    }

    /// The members within local reach of the armed enemies in contact with
    /// the army: those in the fight. Members still walking up behind it are
    /// not in it until they arrive.
    fn in_fight<'b>(&self, members: &[&'b UnitObs]) -> Vec<&'b UnitObs> {
        let touches = |anchor: TilePos, size: (i32, i32)| {
            members
                .iter()
                .any(|member| gap(anchor, size, member.tile, (1, 1)) < CONTACT_TILES)
        };
        let units = self
            .memory
            .units()
            .iter()
            .filter(|unit| {
                crate::defenses::reach(unit.kind) > Fx::ZERO
                    || unit.kind.stats().can_target(Domain::Air)
            })
            .map(|unit| (unit.tile, (1, 1)));
        let buildings = self
            .observation
            .enemy_buildings
            .iter()
            .filter(|building| !building.kind.base_stats().weapons.is_empty())
            .map(|building| (building.anchor, building.kind.size()));
        let contacts: Vec<(TilePos, (i32, i32))> = units
            .chain(buildings)
            .filter(|(anchor, size)| touches(*anchor, *size))
            .collect();
        members
            .iter()
            .copied()
            .filter(|unit| {
                contacts
                    .iter()
                    .any(|(anchor, size)| gap(*anchor, *size, unit.tile, (1, 1)) <= LOCAL_REACH)
            })
            .collect()
    }

    /// Whether the known enemies around the army turn it home: they outweigh
    /// its whole armed strength by the odds the seat gives a fight up at, or
    /// outfly every member. Enemies that outweigh only the members already
    /// in the fight turn back the front alone, onto the army.
    fn outweighs(&self, members: &[&UnitObs], outflown: &[UnitId]) -> bool {
        // Escorts that hit only aircraft hold no ground fight.
        let (strength, opposition) = self.weighed(members, members, members);
        opposition * 1_000 > strength * self.retreat
            || (!outflown.is_empty() && outflown.len() == members.len())
    }

    /// Pulls the members in the fight back onto the army when the enemies
    /// around it outweigh them alone though not the whole army, so the front
    /// neither fights alone nor turns the army home; back with the army they
    /// go on with it, and idle members away from the fight go on too.
    /// Returns whether any fell back.
    fn fall_back(&self, members: &[&UnitObs], goal: TilePos, ledger: &mut Ledger) -> bool {
        let near = self.in_fight(members);
        let front: Vec<&UnitObs> = near
            .iter()
            .copied()
            .filter(|unit| !unit.kind.stats().weapons.is_empty())
            .collect();
        // Only the breachers in the fight answer the guns the front meets.
        let (fighting, opposition) = self.weighed(members, &near, &front);
        if opposition * 1_000 <= fighting * self.retreat {
            return false;
        }
        let body: Vec<&UnitObs> = members
            .iter()
            .copied()
            .filter(|unit| !front.iter().any(|ahead| ahead.id == unit.id))
            .filter(|unit| unit.kind != UnitKind::Sapper && !breacher(unit.kind))
            .collect();
        let Some(middle) = middle_of(self.frame, &body, goal) else {
            return false;
        };
        let back: Vec<UnitId> = front
            .iter()
            .filter(|unit| unit.tile.chebyshev(middle.tile) > GATHER_TILES)
            .map(|unit| unit.id)
            .collect();
        if back.is_empty() {
            return false;
        }
        let on: Vec<UnitId> = body
            .iter()
            .filter(|unit| unit.idle)
            .map(|unit| unit.id)
            .collect();
        if !on.is_empty() {
            ledger.order(hunt(on, goal));
        }
        // Back with the army, they go on with it. With too few orders left
        // for both, the front fights on until the army reaches it rather
        // than come back for nothing or head in again alone.
        if ledger.room() >= 2 && ledger.order(run(back.clone(), middle.tile)) {
            ledger.order(Command::Hunt {
                units: back,
                goal,
                queue: true,
            });
        }
        true
    }

    fn armed(&self, members: &[&UnitObs]) -> Armed {
        let now = self.observation.tick;
        // What an enemy in contact with members by `contact` counts against,
        // if anything: one that can hit ground once it can hit a member there,
        // and one that can hit only aircraft wherever the army is.
        let part = |ground: bool, air: bool, contact: &dyn Fn(&UnitObs) -> bool| {
            let mut near = members.iter().filter(|member| contact(member));
            if ground {
                near.any(|member| member.kind.stats().domain == Domain::Ground || air)
                    .then_some(Against::Army)
            } else {
                (air && near.next().is_some()).then_some(Against::Aircraft)
            }
        };
        let mut armed = Armed::default();
        for unit in self.memory.units() {
            // A Sapper's charge strikes ground without a weapon.
            let ground = crate::defenses::reach(unit.kind) > Fx::ZERO;
            let air = unit.kind.stats().can_target(Domain::Air);
            let contact = |member: &UnitObs| member.tile.chebyshev(unit.tile) <= CONTACT_TILES;
            let piece = (Piece::Unit(unit.kind), unit.value(now));
            match part(ground, air, &contact) {
                Some(Against::Army) => armed.units.push(piece),
                Some(Against::Aircraft) => armed.aircraft.push(piece),
                None => {}
            }
        }
        for building in &self.observation.enemy_buildings {
            let weapons = building.kind.base_stats().weapons;
            let ground = weapons.iter().any(|weapon| weapon.targets.ground);
            let air = weapons
                .iter()
                .any(|weapon| weapon.targets.covers(Domain::Air));
            let contact = |member: &UnitObs| {
                gap(building.anchor, building.kind.size(), member.tile, (1, 1)) < CONTACT_TILES
            };
            match part(ground, air, &contact) {
                Some(Against::Army) => armed.buildings.push(gun(building)),
                Some(Against::Aircraft) => armed.aircraft.push(gun(building)),
                None => {}
            }
        }
        armed
    }

    /// Where the army gathers against `owner`: the open tile within reach of
    /// the seat's start that is nearest `owner`'s start by ground.
    fn rally(&self, owner: PlayerId) -> Option<TilePos> {
        let me = self.observation.me;
        let start = self.map.start(me)?;
        let occupied = |tile: TilePos| {
            self.observation
                .my_buildings
                .iter()
                .any(|building| gap(building.anchor, building.kind.size(), tile, (1, 1)) < 0)
        };
        (-RALLY_SEARCH..=RALLY_SEARCH + 1)
            .flat_map(|dy| (-RALLY_SEARCH..=RALLY_SEARCH + 1).map(move |dx| start.offset(dx, dy)))
            .filter(|tile| self.map.distance(me, *tile) <= RALLY_REACH)
            .filter(|tile| !occupied(*tile))
            .min_by_key(|tile| {
                (
                    self.map.distance(owner, *tile),
                    self.frame.rank(self.frame.home, doubled(*tile)),
                )
            })
    }
}

/// A force as the counter chart weighs it: each piece with its value.
pub(super) type Force = Vec<(Piece, u64)>;

/// The armed enemies the seat knows of around an attack's members, before
/// any breacher answers them, each as the chart weighs it.
#[derive(Default)]
struct Armed {
    /// Remembered units that can hit ground and a member in contact, by
    /// confidence.
    units: Vec<(Piece, u64)>,
    /// Known buildings that can hit ground and a member in contact, by
    /// health.
    buildings: Vec<(Piece, u64)>,
    /// Remembered units by confidence and known buildings by health that
    /// can hit only aircraft, in contact with any member: where the army's
    /// aircraft fly.
    aircraft: Vec<(Piece, u64)>,
}

/// Whom an armed enemy around an attack counts against.
enum Against {
    /// The whole army: it can hit ground, and a member within its contact.
    Army,
    /// The army's aircraft alone: it can hit nothing else.
    Aircraft,
}

/// The known ground defense around `tile`: remembered armed enemy units by
/// confidence, and known enemy buildings that fire on ground by health.
pub(super) fn defense(observation: &ObservationData, memory: &Memory, tile: TilePos) -> u64 {
    defense_around(observation, memory, &[tile], &[])
}

/// The known army an attack on `owner`'s `tiles` would meet, as the chart
/// weighs it: every armed unit of `owner`'s that hits ground the seat has seen
/// and not seen die, last seen on the first tile's ground or in the air, at
/// its full price wherever it now is, with the known enemy buildings guarding
/// any of `tiles`, each counted once. Another enemy's army fights the seat's
/// allies or comes at its home, where the home defense counts it. An army that beats
/// only a target's own guard meets the rest on its way in or at the target,
/// and turns back.
pub(super) fn opposed(
    observation: &ObservationData,
    map: &MapModel,
    memory: &Memory,
    (owner, tiles): (PlayerId, &[TilePos]),
) -> Force {
    let (mut units, buildings) = opposed_mixes(observation, map, memory, (owner, tiles));
    units.extend(buildings);
    units
}

/// [`opposed`] in its two parts, each as the chart weighs it: the armed
/// enemy units, and the guarding buildings.
fn opposed_mixes(
    observation: &ObservationData,
    map: &MapModel,
    memory: &Memory,
    (owner, tiles): (PlayerId, &[TilePos]),
) -> (Force, Force) {
    let ground = tiles.first().and_then(|tile| map.component(*tile));
    let units = memory
        .census_on(map)
        .filter(|(kind, player, on)| {
            *player == owner
                && crate::defenses::reach(*kind) > Fx::ZERO
                && (kind.stats().domain == Domain::Air || *on == ground)
        })
        .map(|(kind, _, _)| (Piece::Unit(kind), u64::from(kind.stats().cost)))
        .collect();
    let buildings = observation
        .enemy_buildings
        .iter()
        .filter(|building| tiles.iter().any(|tile| guards(building, *tile)))
        .map(gun)
        .collect();
    (units, buildings)
}

/// What the breachers among `units` bring against buildings.
fn breaching(observation: &ObservationData, units: &[UnitId]) -> u64 {
    units
        .iter()
        .filter_map(|id| mine(observation, *id))
        .map(against_buildings)
        .sum()
}

/// The known ground defense around any of `tiles`, each defender counted
/// once, leaving out the units in `counted`.
pub(super) fn defense_around(
    observation: &ObservationData,
    memory: &Memory,
    tiles: &[TilePos],
    counted: &[UnitId],
) -> u64 {
    priced(&defense_mix(observation, memory, tiles, counted))
}

/// [`defense_around`] as the chart weighs it.
pub(super) fn defense_mix(
    observation: &ObservationData,
    memory: &Memory,
    tiles: &[TilePos],
    counted: &[UnitId],
) -> Vec<(Piece, u64)> {
    let now = observation.tick;
    let units = memory
        .units()
        .iter()
        .filter(|unit| !counted.contains(&unit.id))
        .filter(|unit| crate::defenses::reach(unit.kind) > Fx::ZERO)
        .filter(|unit| {
            tiles
                .iter()
                .any(|tile| unit.tile.chebyshev(*tile) <= DEFENSE_TILES)
        })
        .map(|unit| (Piece::Unit(unit.kind), unit.value(now)));
    let buildings = observation
        .enemy_buildings
        .iter()
        .filter(|building| tiles.iter().any(|tile| guards(building, *tile)))
        .map(gun);
    units.chain(buildings).collect()
}

/// Whether a known, built enemy building's ground fire reaches `tile`.
pub(super) fn fortified(observation: &ObservationData, tile: TilePos) -> bool {
    guarded(observation, tile, Domain::Ground)
}

/// Whether a known, built enemy building's fire at `domain` reaches `tile`.
pub(super) fn guarded(observation: &ObservationData, tile: TilePos, domain: Domain) -> bool {
    observation.enemy_buildings.iter().any(|building| {
        building.built
            && reach(building, domain).is_some_and(|reach| {
                gap(building.anchor, building.kind.size(), tile, (1, 1)) < reach
            })
    })
}

/// Tiles a known building's ground fire reaches at its current tier, rounded
/// up, or `None` when it cannot fire on ground.
fn ground_reach(building: &BuildingObs) -> Option<i32> {
    reach(building, Domain::Ground)
}

/// Tiles a known building's fire at `domain` reaches at its current tier,
/// rounded up, or `None` when it cannot fire there.
fn reach(building: &BuildingObs, domain: Domain) -> Option<i32> {
    building
        .kind
        .tier_stats(building.tier)
        .weapons
        .iter()
        .filter(|weapon| weapon.targets.covers(domain))
        .map(|weapon| weapon.range.ceil().to_num::<i32>())
        .max()
}

/// Whether `building`'s ground fire reaches a tile of `way`.
fn covers(building: &BuildingObs, way: &Grid<u16>) -> bool {
    let Some(reach) = ground_reach(building) else {
        return false;
    };
    let (anchor, (width, height)) = (building.anchor, building.kind.size());
    (anchor.y - reach..anchor.y + height + reach).any(|y| {
        (anchor.x - reach..anchor.x + width + reach).any(|x| {
            let tile = TilePos::new(x, y);
            way.get(tile).is_some_and(|back| *back != UNREACHABLE)
                && gap(anchor, (width, height), tile, (1, 1)) < reach
        })
    })
}

/// Whether `building` fires on ground and stands around `tile`.
pub(super) fn guards(building: &BuildingObs, tile: TilePos) -> bool {
    building
        .kind
        .base_stats()
        .weapons
        .iter()
        .any(|weapon| weapon.targets.ground)
        && gap(building.anchor, building.kind.size(), tile, (1, 1)) < DEFENSE_TILES
}

/// Whether any visible armed enemy or seen enemy building is within contact
/// of a member.
pub(super) fn contact(observation: &ObservationData, members: &[&UnitObs]) -> bool {
    let near = |tile: TilePos| {
        members
            .iter()
            .any(|unit| unit.tile.chebyshev(tile) <= CONTACT_TILES)
    };
    observation
        .enemy_units
        .iter()
        .any(|enemy| enemy.kind.stats().can_fight() && near(enemy.tile))
        || observation.enemy_buildings.iter().any(|building| {
            building.seen
                && members.iter().any(|unit| {
                    gap(building.anchor, building.kind.size(), unit.tile, (1, 1)) < CONTACT_TILES
                })
        })
}

/// A known building as the chart weighs it: its kind at its rung, by its
/// value.
pub(super) fn gun(building: &BuildingObs) -> (Piece, u64) {
    (
        Piece::Gun(building.kind, building.tier),
        building_value(building),
    )
}

/// The least and most `own` can be worth against the armed `units` and
/// `sure` buildings an attack meets wherever the way runs, with any of the
/// `beyond` buildings that might reach it: each piece's trade against a mix
/// lies between its trade against what is sure and the extremes of its
/// trades against what might join.
fn strength_bounds(
    own: &[(Piece, u64)],
    units: &[(Piece, u64)],
    sure: &[(Piece, u64)],
    beyond: &[(Piece, u64)],
) -> (u64, u64) {
    let certain: Vec<(Piece, u64)> = units.iter().chain(sure).copied().collect();
    let mut low = 0;
    let mut high = 0;
    for (piece, value) in own {
        let base = crate::counters::trade(*piece, &certain);
        let joining = beyond
            .iter()
            .map(|(enemy, _)| crate::counters::pair(*piece, *enemy));
        let (least, most) = joining.fold((base, base), |(least, most), trade| {
            (least.min(trade), most.max(trade))
        });
        low += value * (least * 1_000).isqrt() / 1_000;
        high += value * (most * 1_000).isqrt() / 1_000;
    }
    (low, high)
}

/// The seat's units of the kinds that `fit`, each at its price; with none,
/// every such kind its built producers train, at even value: what a
/// production need is weighed for.
pub(super) fn fitting(observation: &ObservationData, fits: impl Fn(UnitKind) -> bool) -> Force {
    let owned: Force = observation
        .my_units
        .iter()
        .filter(|unit| fits(unit.kind))
        .map(|unit| (Piece::Unit(unit.kind), u64::from(unit.kind.stats().cost)))
        .collect();
    if !owned.is_empty() {
        return owned;
    }
    UnitKind::ALL
        .into_iter()
        .filter(|kind| fits(*kind))
        .filter(|kind| {
            BuildingKind::ALL
                .into_iter()
                .filter(|building| crate::investments::built(observation, *building))
                .any(|building| {
                    crate::composition::producible(observation, building).any(|each| each == *kind)
                })
        })
        .map(|kind| (Piece::Unit(kind), 1_000))
        .collect()
}

/// What `side` comes to at its price.
pub(super) fn priced(side: &[(Piece, u64)]) -> u64 {
    side.iter().map(|(_, value)| value).sum()
}

/// `units`' striking strength, each as its kind at what it adds against a
/// building.
pub(super) fn striking_mix<'u>(units: impl IntoIterator<Item = &'u UnitObs>) -> Force {
    force_of(units, striking)
}

/// `units` as the chart weighs them, each as its kind at its `worth`.
pub(super) fn force_of<'u>(
    units: impl IntoIterator<Item = &'u UnitObs>,
    worth: impl Fn(&UnitObs) -> u64,
) -> Force {
    units
        .into_iter()
        .map(|unit| (Piece::Unit(unit.kind), worth(unit)))
        .filter(|(_, value)| *value > 0)
        .collect()
}

/// What `units` add against `enemy`: each one's `worth` weighed by what its
/// kind trades against them.
pub(super) fn worth_against<'e>(
    enemy: &'e [(Piece, u64)],
    worth: impl Fn(&UnitObs) -> u64 + 'e,
) -> impl Fn(&UnitObs) -> u64 + 'e {
    move |unit: &UnitObs| worth(unit) * weight(Piece::Unit(unit.kind), enemy) / 1_000
}

/// A known building's price with every upgrade it reached, discounted by its
/// missing health at that tier.
pub(crate) fn building_value(building: &BuildingObs) -> u64 {
    let paid = u64::from(building.kind.invested_cost(building.tier));
    let max_hp = building.kind.tier_stats(building.tier).max_hp;
    paid * u64::from(building.hp) / u64::from(max_hp.max(1))
}

/// Units nearest `rally` first until what they bring against a building
/// reaches `need`, at most `room` of them, by id.
pub(super) fn recruit(
    frame: HomeFrame,
    fit: &[&UnitObs],
    rally: TilePos,
    need: u64,
    room: usize,
) -> Vec<UnitId> {
    recruit_by(frame, fit, rally, need, room, striking)
}

/// Units nearest `rally` first until their `worth` reaches `need`, at most
/// `room` of them, by id.
pub(super) fn recruit_by(
    frame: HomeFrame,
    fit: &[&UnitObs],
    rally: TilePos,
    need: u64,
    room: usize,
    worth: impl Fn(&UnitObs) -> u64,
) -> Vec<UnitId> {
    let mut sorted = fit.to_vec();
    sorted.sort_by_key(|unit| (frame.rank(doubled(rally), doubled(unit.tile)), unit.id));
    let mut have = 0;
    let mut recruits = Vec::new();
    for unit in sorted.into_iter().take(room) {
        if have >= need {
            break;
        }
        have += worth(unit);
        recruits.push(unit.id);
    }
    recruits.sort_unstable();
    recruits
}

/// What `unit` adds against a building: its value if it can hit ground.
/// Anti-air escorts go along but cannot take the target.
pub(super) fn striking(unit: &UnitObs) -> u64 {
    if hits(unit, Domain::Ground) {
        value(unit)
    } else {
        0
    }
}

/// A line, siege, anti-air or anti-heavy unit at `health` per mille or better.
fn eligible(unit: &UnitObs, health: u32) -> bool {
    matches!(
        composition::role(unit.kind),
        Some(Role::Line | Role::Siege | Role::AntiAir | Role::AntiHeavy)
    ) && healthy(unit, health)
}

pub(super) fn healthy(unit: &UnitObs, health: u32) -> bool {
    u64::from(unit.hp) * 1_000 >= u64::from(unit.kind.stats().max_hp) * u64::from(health)
}

/// The members of `units` that fight, and whether only point defenders are
/// left. Point defenders follow an army; they never decide where it is or
/// what it meets.
fn fighters<'a>(observation: &'a ObservationData, units: &[UnitId]) -> (Vec<&'a UnitObs>, bool) {
    let everyone: Vec<&UnitObs> = units
        .iter()
        .filter_map(|id| mine(observation, *id))
        .collect();
    let fighting: Vec<&UnitObs> = everyone
        .iter()
        .copied()
        .filter(|unit| !screens(unit))
        .collect();
    let stranded = fighting.is_empty() && !everyone.is_empty();
    (fighting, stranded)
}

/// Whether `unit` shields an army from shells rather than fighting in it.
fn screens(unit: &UnitObs) -> bool {
    composition::role(unit.kind) == Some(Role::Screen)
}

/// Whether `unit` can get to a target whose approach lies in `component`.
fn reaches(map: &MapModel, unit: &UnitObs, component: Option<u32>) -> bool {
    unit.kind.stats().domain == Domain::Air || map.component(unit.tile) == component
}

/// Army value under which the seat does not attack.
pub(crate) fn minimum(stance: BotStance) -> u64 {
    match stance {
        BotStance::Turtle => 800,
        BotStance::Balanced => 600,
        BotStance::Aggressive => 450,
    }
}

/// Whether the seat attacks with one army of everything it can spare, rather
/// than several attacks each sized to its own target that meet the enemy one
/// at a time: a difficulty limit, the two lowest rungs' readable mistake.
pub(crate) fn concentrates(difficulty: BotDifficulty) -> bool {
    match difficulty {
        BotDifficulty::Scrapheap | BotDifficulty::Salvage => false,
        BotDifficulty::Standard | BotDifficulty::Veteran | BotDifficulty::Prime => true,
    }
}

/// Per mille of the value of its moving members that must stand at a
/// staging spot before a seat's army goes in while the rest are still on
/// their way, or `None` for the two lowest rungs, which walk straight in as
/// a column: a difficulty limit on how well a seat attacks. Veteran and Prime
/// wait for more of the army than Standard.
fn staging(difficulty: BotDifficulty) -> Option<u64> {
    match difficulty {
        BotDifficulty::Scrapheap | BotDifficulty::Salvage => None,
        BotDifficulty::Standard => Some(700),
        BotDifficulty::Veteran | BotDifficulty::Prime => Some(850),
    }
}

/// Whether a seat whose best target is out of its army's reach goes after
/// the best one the army can beat instead of holding it at home: a
/// difficulty limit on target choice. The two lowest rungs wait until they
/// can beat the best.
fn falls_back(difficulty: BotDifficulty) -> bool {
    match difficulty {
        BotDifficulty::Scrapheap | BotDifficulty::Salvage => false,
        BotDifficulty::Standard | BotDifficulty::Veteran | BotDifficulty::Prime => true,
    }
}

/// Whether a seat counts the known defenses whose fire reaches its way to a
/// target, not only those around it: a difficulty limit on estimate
/// accuracy, which the two lowest rungs lack.
fn surveys(difficulty: BotDifficulty) -> bool {
    match difficulty {
        BotDifficulty::Scrapheap | BotDifficulty::Salvage => false,
        BotDifficulty::Standard | BotDifficulty::Veteran | BotDifficulty::Prime => true,
    }
}

/// Whether an attack travelling out of contact lends its units to a defense
/// at home: the two lowest rungs' readable mistake, a difficulty limit.
/// Higher rungs keep an army that has set out together.
pub(super) fn lends(difficulty: BotDifficulty) -> bool {
    match difficulty {
        BotDifficulty::Scrapheap | BotDifficulty::Salvage => true,
        BotDifficulty::Standard | BotDifficulty::Veteran | BotDifficulty::Prime => false,
    }
}

/// Whether units freed while an attack travels or fights join it where it
/// is, rather than waiting at home until it comes back to regroup: a
/// difficulty limit.
fn reinforces(difficulty: BotDifficulty) -> bool {
    matches!(difficulty, BotDifficulty::Veteran | BotDifficulty::Prime)
}

/// Whether a seat's attack keeps together on its way in: it advances
/// without stopping for what it passes until it meets the enemy, then hunts
/// as one, and units that join it on the way go to its army rather than past
/// it to the target; units that join a defense already at its fight go to
/// the defenders there before they hunt. A difficulty limit on how well a
/// seat attacks and defends.
pub(super) fn marches(difficulty: BotDifficulty) -> bool {
    difficulty == BotDifficulty::Prime
}

/// Per mille of a mission's strength the enemies around it must reach before
/// it withdraws: even odds, given up to a tenth sooner with guile and up to a
/// tenth later without it, a personality limit.
pub(super) fn outweighed(profile: &ResolvedProfile) -> u64 {
    1_100 - 2 * u64::from(profile.traits.guile.min(100))
}

/// Stream of the two lowest rungs' misjudgments of enemy strength.
const MISJUDGE_STREAM: u64 = 0x0B07_1630;

/// Per mille by which a seat's sense of the enemy's strength strays at
/// most, either way, or `None` where it is exact: a difficulty limit on
/// estimate accuracy. Scrapheap strays the widest, so it often throws a
/// small army at a much stronger one.
fn misjudged(difficulty: BotDifficulty) -> Option<u32> {
    match difficulty {
        BotDifficulty::Scrapheap => Some(850),
        BotDifficulty::Salvage => Some(600),
        BotDifficulty::Standard | BotDifficulty::Veteran | BotDifficulty::Prime => None,
    }
}

/// Ticks one misjudgment of enemy strength lasts: a difficulty limit on
/// estimate accuracy. A fresh misjudgment every decision would average out
/// into a bias: the seat would set out on its luckiest draw and pull back on
/// its unluckiest.
const MISJUDGE_TICKS: u64 = 600;

/// Per mille of the enemy's known strength a seat believes it faces at
/// `tick`: exact above the two lowest rungs; for them, a deterministic draw
/// from the personality seed for each stretch of `MISJUDGE_TICKS`, within
/// the rung's [`misjudged`] spread, so it sometimes attacks into a stronger
/// army and sometimes pulls back from a weaker one.
fn misjudge(profile: &ResolvedProfile, tick: u64) -> u64 {
    let Some(spread) = misjudged(profile.difficulty) else {
        return 1_000;
    };
    let stretch = tick / MISJUDGE_TICKS;
    let mut rng = Pcg32::new(
        profile.personality_seed.wrapping_add(stretch),
        MISJUDGE_STREAM,
    );
    u64::from(1_000 - spread + rng.next_below(2 * spread + 1))
}

impl Missions {
    /// The margin an attack must bring now: `full` less one relief for each
    /// waiting step of `step` ticks since the wait began, never under the
    /// floor, and never above what the wait has already earned.
    fn earned(&self, full: u64, (now, step): (u64, u64)) -> u64 {
        self.waiting.map_or(full, |wait| {
            let waited = (now - wait.since) / step.max(1);
            full.saturating_sub(waited.saturating_mul(WAIT_RELIEF))
                .max(MARGIN_FLOOR)
                .min(wait.margin)
        })
    }
}

/// The largest margin any rung asks: a restored wait's margin above it was
/// not recorded by this seat.
pub(super) fn largest_margin() -> u64 {
    BotDifficulty::ALL
        .map(margin)
        .into_iter()
        .max()
        .unwrap_or(0)
}

/// Ticks one waiting step lasts: [`WAIT_STEP`], shortened while any one
/// enemy is known to hold more economy buildings than the seat, by the share
/// of that lead a seat of `difficulty` reads. A seat out-built while it
/// waits brings its attack sooner, before the enemy's economy runs away.
fn wait_step(observation: &ObservationData, map: &MapModel, difficulty: BotDifficulty) -> u64 {
    let own = economy_of(observation.my_buildings.iter()).max(1);
    let theirs = map
        .hostiles(observation.me)
        .map(|enemy| {
            economy_of(
                observation
                    .enemy_buildings
                    .iter()
                    .filter(|building| building.player == enemy),
            )
        })
        .max()
        .unwrap_or(0);
    let lead = theirs.saturating_sub(own);
    WAIT_STEP * own * 1_000 / (own * 1_000 + lead * reads_lead(difficulty))
}

/// The economy buildings among `buildings` that stand: each Foundry,
/// Extractor and Reclaimer once, and each Extractor once more for every rung
/// it was refitted.
fn economy_of<'a>(buildings: impl Iterator<Item = &'a BuildingObs>) -> u64 {
    buildings
        .filter(|building| building.built)
        .map(|building| match building.kind {
            BuildingKind::Foundry | BuildingKind::Reclaimer => 1,
            BuildingKind::Extractor => 1 + u64::from(building.tier),
            _ => 0,
        })
        .sum()
}

/// Per mille of an enemy's known economy lead a seat of `difficulty` reads
/// into how soon its waiting army's margin falls: a limit on estimate
/// accuracy. The top rung reads it whole, and the lowest never notices.
fn reads_lead(difficulty: BotDifficulty) -> u64 {
    match difficulty {
        BotDifficulty::Scrapheap => 0,
        BotDifficulty::Salvage => 250,
        BotDifficulty::Standard | BotDifficulty::Veteran => 500,
        BotDifficulty::Prime => 1_000,
    }
}

/// Per mille of the known opposition at a target that a mission must bring:
/// the top rung commits on a smaller edge, as its estimates and execution
/// earn, and the lowest recklessly on barely any. A difficulty limit.
pub(crate) fn margin(difficulty: BotDifficulty) -> u64 {
    match difficulty {
        BotDifficulty::Scrapheap => 1_100,
        BotDifficulty::Salvage => 2_500,
        BotDifficulty::Standard | BotDifficulty::Veteran => 2_000,
        BotDifficulty::Prime => 1_500,
    }
}

#[cfg(test)]
mod tests;
