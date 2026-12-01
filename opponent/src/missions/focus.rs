//! Focus fire: an engaged mission's members that already reach one enemy
//! shoot it together, the one each rung judges weakest, or at the top rung
//! the unit or armed structure whose fire they stop soonest, while the rest
//! keep their own orders. Nobody chases an enemy a member already reaches, so
//! focusing never pulls a member out of position or sends it after an enemy
//! it cannot walk to. Members a direct-fire shooter outranges, with nothing
//! else in reach, close on it while it outranges them and stands clear of
//! known guns, joined by every member that can hit it there, so they do not
//! close one by one: left alone, they stand and die to it, or keep on at a
//! building while it shoots them. A defense sent at artillery keeps after
//! it. Members that pick their own targets heaviest first keep their own
//! aim: the weakest enemy would waste their single heavy shot.

use super::attack::guarded;
use super::{Missions, Objective, Task, hunt, mine, reached};
use crate::decision::Ledger;
use crate::frame::{HomeFrame, doubled, footprint_centre};
use crate::map::{MapModel, Shot};
use aftermine_sim::observation::{BuildingObs, ObservationData, UnitObs};
use aftermine_sim::scenario::BotDifficulty;
use aftermine_sim::stats::{Domain, TargetPriority, WeaponStats};
use aftermine_sim::{AttackTarget, Command, UnitId};
use chassis::fx::{Fx, Vec2Fx};
use chassis::grid::TilePos;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

/// What a fight focuses: an enemy unit, or at the top rung an armed enemy
/// structure, known by its owner, kind and footprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Focus {
    Unit(UnitId),
    Structure(Objective),
}

impl Focus {
    /// The enemy unit focused, if a unit.
    pub(super) fn unit(self) -> Option<UnitId> {
        match self {
            Self::Unit(id) => Some(id),
            Self::Structure(_) => None,
        }
    }

    /// The focus as the seat sees it now: a unit in sight, or a structure
    /// in sight that stands built and armed. `None` once it fell, left
    /// sight or is only remembered.
    pub(super) fn sighted(self, observation: &ObservationData) -> Option<Sighted<'_>> {
        match self {
            Self::Unit(id) => observation
                .enemy_units
                .iter()
                .find(|enemy| enemy.id == id)
                .map(Sighted::Unit),
            Self::Structure(target) => observation
                .enemy_buildings
                .iter()
                .find(|building| {
                    building.player == target.owner
                        && building.kind == target.building
                        && building.anchor == target.anchor
                        && standing_gun(building)
                })
                .map(Sighted::Structure),
        }
    }
}

/// Every enemy structure in sight standing built and armed.
pub(crate) fn guns(observation: &ObservationData) -> impl Iterator<Item = Sighted<'_>> {
    observation
        .enemy_buildings
        .iter()
        .filter(|building| standing_gun(building))
        .map(Sighted::Structure)
}

/// Whether `building` is in sight, built and armed: a gun focus fire can
/// order an attack on.
fn standing_gun(building: &BuildingObs) -> bool {
    building.seen
        && building.built
        && !building.provisional
        && !building.kind.tier_stats(building.tier).weapons.is_empty()
}

/// A focus in sight.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Sighted<'a> {
    Unit(&'a UnitObs),
    Structure(&'a BuildingObs),
}

impl Sighted<'_> {
    /// The attack order's target.
    pub(crate) fn target(self) -> AttackTarget {
        match self {
            Self::Unit(enemy) => AttackTarget::Unit(enemy.id),
            Self::Structure(building) => AttackTarget::Building(building.id),
        }
    }

    /// Whether one of `unit`'s weapons can hit it.
    pub(crate) fn hit_by(self, unit: &UnitObs) -> bool {
        let domain = self.domain();
        unit.kind
            .stats()
            .weapons
            .iter()
            .any(|weapon| weapon.targets.covers(domain))
    }

    /// The domain a shot at it must cover.
    fn domain(self) -> Domain {
        match self {
            Self::Unit(enemy) => enemy.body_domain(),
            Self::Structure(_) => Domain::Ground,
        }
    }

    /// Whether `unit` standing at `from` hits it: a weapon covering its
    /// domain in range, past minimum range, with a clear shot as the
    /// simulation traces it, measured to a unit's tile centre and to a
    /// structure's nearest edge, from its ground unless the unit flies.
    pub(crate) fn reached_from(self, map: &MapModel, unit: &UnitObs, from: TilePos) -> bool {
        let domain = self.domain();
        let shooter = unit.kind.stats().domain;
        if shooter == Domain::Ground {
            let ground = map.component(from);
            let same = match self {
                Self::Unit(enemy) => map.component(enemy.tile) == ground,
                Self::Structure(building) => {
                    map.component(building.anchor) == ground
                        || crate::frame::ring(building.anchor, building.kind.size())
                            .any(|tile| map.component(tile) == ground)
                }
            };
            if ground.is_none() || !same {
                return false;
            }
        }
        let start = doubled(from);
        let (aim, footing) = match self {
            Self::Unit(enemy) => (doubled(enemy.tile), enemy.tile),
            Self::Structure(building) => {
                let footprint = crate::placement::Footprint::of(building.kind, building.anchor);
                let aim = footprint.nearest(start);
                (aim, footprint.tile_at(aim))
            }
        };
        let (dx, dy) = (aim.0 - start.0, aim.1 - start.1);
        let distance_sq = Fx::from_num(dx * dx + dy * dy) / 4;
        let point = |(x, y): (i64, i64)| Vec2Fx::new(Fx::from_num(x) / 2, Fx::from_num(y) / 2);
        unit.kind
            .stats()
            .weapons
            .iter()
            .filter(|weapon| weapon.targets.covers(domain))
            .any(|weapon| {
                distance_sq <= weapon.range * weapon.range
                    && distance_sq >= weapon.minimum_range * weapon.minimum_range
                    && map.clear_shot(
                        point(start),
                        point(aim),
                        (from, footing),
                        Shot::of(weapon, shooter, domain),
                    )
            })
    }

    /// Its health.
    fn hp(self) -> u32 {
        match self {
            Self::Unit(enemy) => enemy.hp,
            Self::Structure(building) => building.hp,
        }
    }

    /// Its weapons.
    fn weapons(self) -> &'static [WeaponStats] {
        match self {
            Self::Unit(enemy) => enemy.kind.stats().weapons,
            Self::Structure(building) => building.kind.tier_stats(building.tier).weapons,
        }
    }

    /// Whether it carries a weapon or a charge.
    fn armed(self) -> bool {
        match self {
            Self::Unit(enemy) => {
                !enemy.kind.stats().weapons.is_empty() || enemy.kind.stats().demolition.is_some()
            }
            Self::Structure(_) => true,
        }
    }

    /// Its doubled centre.
    fn centre(self) -> (i64, i64) {
        match self {
            Self::Unit(enemy) => doubled(enemy.tile),
            Self::Structure(building) => footprint_centre(building.kind, building.anchor),
        }
    }

    /// A stable handle, units before structures.
    fn tag(self) -> (bool, u32) {
        match self {
            Self::Unit(enemy) => (false, enemy.id.0),
            Self::Structure(building) => (true, building.id.0),
        }
    }

    /// The focus it is.
    fn focus(self) -> Focus {
        match self {
            Self::Unit(enemy) => Focus::Unit(enemy.id),
            Self::Structure(building) => Focus::Structure(Objective {
                owner: building.player,
                building: building.kind,
                anchor: building.anchor,
            }),
        }
    }
}

/// Damage per thousand ticks `weapon` deals at `damage` a hit.
fn rate(weapon: &WeaponStats, damage: u32) -> u64 {
    u64::from(damage) * 1_000 / u64::from(weapon.cooldown_ticks.max(1))
}

/// How fast `shooters` firing at `target` remove the danger it poses to
/// `members`, as the simulation's own target picking weighs it: the damage
/// rate its weapons turn on the members' domains, or half its whole rate
/// when none can hit them, times the shooters' damage rate against it, over
/// its health.
fn worth(target: Sighted, members: &[&UnitObs], shooters: &[&UnitObs]) -> u128 {
    let weapons = target.weapons();
    let against: u64 = weapons
        .iter()
        .filter(|weapon| {
            members
                .iter()
                .any(|unit| weapon.targets.covers(unit.body_domain()))
        })
        .map(|weapon| rate(weapon, weapon.damage))
        .sum();
    let danger = if against > 0 {
        against
    } else {
        weapons
            .iter()
            .map(|weapon| rate(weapon, weapon.damage))
            .sum::<u64>()
            / 2
            + 1
    };
    let domain = target.domain();
    // Every gun of a shooter that covers the target fires on it, both of a
    // Roc's included.
    let shot: u64 = shooters
        .iter()
        .flat_map(|unit| unit.kind.stats().weapons.iter())
        .filter(|weapon| weapon.targets.covers(domain))
        .map(|weapon| rate(weapon, weapon.damage))
        .sum();
    (u128::from(danger) * u128::from(shot) * 1_000 / u128::from(target.hp().max(1))).max(1)
}

/// Tiles from a member inside which an enemy can be focused.
const FOCUS_TILES: i32 = 6;

impl Missions {
    /// Points every engaged mission at an enemy that outranges its members,
    /// else at the reachable enemy it judges weakest, keeping a focus while
    /// it lasts and ordering only when it changes.
    pub(crate) fn focus(
        &mut self,
        observation: &ObservationData,
        map: &MapModel,
        frame: HomeFrame,
        difficulty: BotDifficulty,
        ledger: &mut Ledger,
    ) {
        for mission in &mut self.list {
            let members: Vec<&UnitObs> = mission
                .units
                .iter()
                .filter_map(|id| mine(observation, *id))
                .filter(|unit| unit.kind.stats().target_priority == TargetPriority::Danger)
                // One sent running this decision keeps that order.
                .filter(|unit| !ledger.running(unit.id))
                .collect();
            let defending = matches!(mission.task, Task::Defend { .. });
            let pursued = ledger.pursued(mission.id);
            let holds = pursued.is_some_and(|pursued| pursued.holds);
            // Members of a defense falling back close on nothing until they
            // reach the post: closing in on the way, they die a few at a
            // time while the rest go on. Those an enemy already reaches
            // still fire on it.
            let falls = pursued.and_then(|pursued| pursued.falls);
            let closing: Vec<&UnitObs> = members
                .iter()
                .copied()
                .filter(|unit| {
                    falls.is_none_or(|post| {
                        unit.tile.chebyshev(post) <= super::defense::RESERVE_TILES
                    })
                })
                .collect();
            let goal = mission.goal;
            let Some(focus) = mission.task.focus() else {
                continue;
            };
            if crate::micro::handles(difficulty) {
                top(
                    (observation, map, frame),
                    (goal, defending, holds),
                    (&members, &closing),
                    focus,
                    ledger,
                );
                continue;
            }
            let legal = |enemy: &UnitObs| !shooters(map, &members, enemy).is_empty();
            // A defense sent at artillery closes on it before it can shoot,
            // and one sent at an unarmed intruder, such as a builder raising
            // a site, holds the target it chose. Held past reach, a focus on
            // a shooter that steps back would draw its members after it.
            let kept = focus.and_then(Focus::unit).and_then(|id| {
                observation
                    .enemy_units
                    .iter()
                    .find(|enemy| enemy.id == id)
                    .filter(|enemy| {
                        legal(enemy)
                            || (defending
                                && (reached(enemy.kind) || enemy.kind.stats().weapons.is_empty()))
                    })
            });
            if kept.is_some() {
                continue;
            }
            let goal_tile = goal;
            let goal = doubled(goal);
            let key = |enemy: &&UnitObs| {
                (
                    health(difficulty, enemy),
                    frame.rank(goal, doubled(enemy.tile)),
                    enemy.id,
                )
            };
            if let Some(enemy) = outranger(observation, map, &closing, key) {
                if close_on((observation, map), &closing, enemy, ledger) {
                    *focus = Some(Focus::Unit(enemy.id));
                }
                continue;
            }
            let next = observation
                .enemy_units
                .iter()
                .filter(|enemy| threatens(enemy, &members) && legal(enemy))
                .min_by_key(key);
            match next {
                Some(enemy) => {
                    let mut units = shooters(map, &members, enemy);
                    units.sort_unstable();
                    let attack = Command::Attack {
                        units,
                        target: AttackTarget::Unit(enemy.id),
                        queue: false,
                    };
                    if ledger.order(attack) {
                        *focus = Some(Focus::Unit(enemy.id));
                    }
                }
                // Members their mission already ordered this decision keep
                // that order.
                None if focus.is_some()
                    && ledger.order(hunt(
                        members
                            .iter()
                            .filter(|unit| !unit.kind.stats().weapons.is_empty())
                            .map(|unit| unit.id)
                            .filter(|id| !ledger.ordered(*id))
                            .collect(),
                        goal_tile,
                    )) =>
                {
                    *focus = None;
                }
                None => {}
            }
        }
    }
}

/// The top rung's focus for a mission's `members`: the enemy unit or armed
/// structure in their reach whose fire their shooters stop soonest, unarmed
/// ones last. A focus held is kept until a rival is armed where it is not,
/// or clearly worth more, so small changes in health never flip it. With
/// none held, members an enemy outranges close on it first, as at every
/// rung, of those `closing` may; a structure is never closed on. A defense
/// takes only enemies that can hit its members, keeps the artillery or
/// intruder it was sent at, and takes no structure while its pursuit holds
/// a target.
fn top(
    (observation, map, frame): (&ObservationData, &MapModel, HomeFrame),
    (goal, defending, holds): (TilePos, bool, bool),
    (members, closing): (&[&UnitObs], &[&UnitObs]),
    focus: &mut Option<Focus>,
    ledger: &mut Ledger,
) {
    let sighted = focus.and_then(|focus| focus.sighted(observation));
    if defending
        && let Some(Sighted::Unit(enemy)) = sighted
        && (reached(enemy.kind) || enemy.kind.stats().weapons.is_empty())
    {
        return;
    }
    let mut candidates: Vec<Sighted> = observation
        .enemy_units
        .iter()
        .filter(|enemy| !defending || threatens(enemy, members))
        .map(Sighted::Unit)
        .collect();
    if !(defending && holds) {
        candidates.extend(
            observation
                .enemy_buildings
                .iter()
                .filter(|building| standing_gun(building))
                .filter(|building| !defending || menaces(building, members))
                .map(Sighted::Structure),
        );
    }
    let scored: Vec<(Sighted, Vec<&UnitObs>, u128)> = candidates
        .into_iter()
        .filter_map(|target| {
            let shooting: Vec<&UnitObs> = members
                .iter()
                .copied()
                .filter(|unit| target.reached_from(map, unit, unit.tile))
                .collect();
            (!shooting.is_empty()).then(|| {
                let worth = worth(target, members, &shooting);
                (target, shooting, worth)
            })
        })
        .collect();
    let rank = doubled(goal);
    let best = scored.iter().min_by_key(|(target, _, worth)| {
        (
            !target.armed(),
            Reverse(*worth),
            frame.rank(rank, target.centre()),
            target.tag(),
        )
    });
    let held = sighted.and_then(|held| {
        scored
            .iter()
            .find(|(target, ..)| target.tag() == held.tag())
    });
    if let Some((held, _, kept)) = held {
        let beaten = best.is_some_and(|(best, _, worth)| {
            best.tag() != held.tag() && ((best.armed() && !held.armed()) || *worth * 2 > *kept * 3)
        });
        if !beaten {
            return;
        }
    } else {
        let rank_closing = |enemy: &&UnitObs| {
            let closers: Vec<&UnitObs> = outranged(observation, map, closing, enemy)
                .iter()
                .filter_map(|id| closing.iter().copied().find(|unit| unit.id == *id))
                .collect();
            (
                Reverse(worth(Sighted::Unit(enemy), members, &closers)),
                frame.rank(rank, doubled(enemy.tile)),
                enemy.id,
            )
        };
        if let Some(enemy) = outranger(observation, map, closing, rank_closing) {
            if close_on((observation, map), closing, enemy, ledger) {
                *focus = Some(Focus::Unit(enemy.id));
            }
            return;
        }
    }
    match best {
        Some((target, shooting, _)) => {
            let mut units: Vec<UnitId> = shooting.iter().map(|unit| unit.id).collect();
            units.sort_unstable();
            let attack = Command::Attack {
                units,
                target: target.target(),
                queue: false,
            };
            if ledger.order(attack) {
                *focus = Some(target.focus());
            }
        }
        None if focus.is_some()
            && ledger.order(hunt(
                members
                    .iter()
                    .filter(|unit| !unit.kind.stats().weapons.is_empty())
                    .map(|unit| unit.id)
                    .filter(|id| !ledger.ordered(*id))
                    .collect(),
                goal,
            )) =>
        {
            *focus = None;
        }
        None => {}
    }
}

/// Whether armed enemy `building` stands within focus reach of a member and
/// can hit one.
fn menaces(building: &BuildingObs, members: &[&UnitObs]) -> bool {
    let weapons = building.kind.tier_stats(building.tier).weapons;
    members.iter().any(|unit| {
        crate::frame::gap(building.anchor, building.kind.size(), unit.tile, (1, 1)) <= FOCUS_TILES
            && weapons
                .iter()
                .any(|weapon| weapon.targets.covers(unit.body_domain()))
    })
}

/// How wounded `enemy` looks when choosing a focus, lowest first: a
/// difficulty limit on judging targets. Veteran reads its exact health,
/// Standard only the quarter of its health bar it shows, and the two lowest
/// rungs ignore wounds and take the enemy nearest the mission's goal. The
/// top rung weighs threat instead (see [`top`]).
fn health(difficulty: BotDifficulty, enemy: &UnitObs) -> u32 {
    match difficulty {
        BotDifficulty::Scrapheap | BotDifficulty::Salvage => 0,
        BotDifficulty::Standard => (4 * enemy.hp).div_ceil(enemy.kind.stats().max_hp.max(1)),
        BotDifficulty::Veteran | BotDifficulty::Prime => enemy.hp,
    }
}

/// Closes on `enemy`, which outranges some of `members`, with the members
/// that reach it and its [`closers`]. True when the order goes out.
fn close_on(
    (observation, map): (&ObservationData, &MapModel),
    members: &[&UnitObs],
    enemy: &UnitObs,
    ledger: &mut Ledger,
) -> bool {
    let mut units = closers(observation, map, members, enemy);
    units.extend(shooters(map, members, enemy));
    units.sort_unstable();
    units.dedup();
    ledger.order(Command::Attack {
        units,
        target: AttackTarget::Unit(enemy.id),
        queue: false,
    })
}

/// The members that close on `enemy` while it outranges some of them, by
/// id: those it [`outranged`], and with them every other member near it, on
/// its ground unless they fly, that can hit it and reaches no other enemy
/// that threatens it. The outranged alone would close one by one and die
/// on the way in while the rest stood by. None while it outranges none.
fn closers(
    observation: &ObservationData,
    map: &MapModel,
    members: &[&UnitObs],
    enemy: &UnitObs,
) -> Vec<UnitId> {
    let mut closers = outranged(observation, map, members, enemy);
    if closers.is_empty() {
        return closers;
    }
    let target = Sighted::Unit(enemy);
    let ground = map.component(enemy.tile);
    closers.extend(
        members
            .iter()
            .filter(|unit| unit.tile.chebyshev(enemy.tile) <= FOCUS_TILES)
            .filter(|unit| {
                unit.kind.stats().domain != Domain::Ground
                    || (ground.is_some() && map.component(unit.tile) == ground)
            })
            .filter(|unit| target.hit_by(unit))
            .filter(|unit| !guarded(observation, enemy.tile, unit.kind.stats().domain))
            .filter(|unit| {
                !observation.enemy_units.iter().any(|other| {
                    other.id != enemy.id
                        && threatens(other, &[*unit])
                        && !shooters(map, &[*unit], other).is_empty()
                })
            })
            .map(|unit| unit.id),
    );
    closers.sort_unstable();
    closers.dedup();
    closers
}

/// The enemy in sight that outranges members, standing clear of known guns
/// that hit them, first by `key`: the one they close on before any they
/// already reach.
pub(super) fn outranger<'a, K: Ord>(
    observation: &'a ObservationData,
    map: &MapModel,
    members: &[&UnitObs],
    key: impl Fn(&&'a UnitObs) -> K,
) -> Option<&'a UnitObs> {
    observation
        .enemy_units
        .iter()
        .filter(|enemy| !outranged(observation, map, members, enemy).is_empty())
        .min_by_key(key)
}

/// The members `enemy` hits with direct fire from beyond their reach, by
/// id: in its range with a clear shot, able to hit it themselves only from
/// closer, reaching no other enemy that threatens them, on its ground unless
/// they fly, and where no known gun that hits them reaches it. They close on
/// it; artillery is answered as it is reached instead.
pub(super) fn outranged(
    observation: &ObservationData,
    map: &MapModel,
    members: &[&UnitObs],
    enemy: &UnitObs,
) -> Vec<UnitId> {
    let stats = enemy.kind.stats();
    // A gun that outreaches the focus radius, such as a Piledriver's, hits
    // members from past it.
    let reach = stats
        .weapons
        .iter()
        .filter(|weapon| !weapon.indirect)
        .map(|weapon| weapon.range.ceil().to_num::<i32>())
        .max()
        .unwrap_or(0)
        .max(FOCUS_TILES);
    let mut closers: Vec<UnitId> = members
        .iter()
        .filter(|unit| unit.tile.chebyshev(enemy.tile) <= reach)
        .filter(|unit| !guarded(observation, enemy.tile, unit.kind.stats().domain))
        .filter(|unit| {
            unit.kind.stats().domain != Domain::Ground
                || map
                    .component(unit.tile)
                    .is_some_and(|ground| map.component(enemy.tile) == Some(ground))
        })
        .filter(|unit| {
            let domain = unit.body_domain();
            let distance_sq = distance_sq(unit, enemy);
            let hit = stats.weapons.iter().filter(|weapon| {
                !weapon.indirect
                    && weapon.targets.covers(domain)
                    && distance_sq <= weapon.range * weapon.range
                    && distance_sq >= weapon.minimum_range * weapon.minimum_range
                    && map.clear_shot(
                        enemy.tile.center(),
                        unit.tile.center(),
                        (enemy.tile, unit.tile),
                        Shot::of(weapon, stats.domain, domain),
                    )
            });
            let Some(range) = hit.map(|weapon| weapon.range).max() else {
                return false;
            };
            let target = enemy.body_domain();
            let own = unit
                .kind
                .stats()
                .weapons
                .iter()
                .filter(|weapon| weapon.targets.covers(target))
                .map(|weapon| weapon.range)
                .max();
            own.is_some_and(|own| own < range)
                && shooters(map, &[*unit], enemy).is_empty()
                && !observation.enemy_units.iter().any(|other| {
                    other.id != enemy.id
                        && threatens(other, &[*unit])
                        && !shooters(map, &[*unit], other).is_empty()
                })
        })
        .map(|unit| unit.id)
        .collect();
    closers.sort_unstable();
    closers
}

/// The members of `units` on an armed `focus` in sight: those that reach it
/// and its [`closers`], as the focus orders them; for a structure, only
/// those that reach it. Its mission leaves them
/// on it rather than sending them on again, unless it is `dropping` them or
/// turns to a `gun` other than the focus.
pub(super) fn engaged(
    observation: &ObservationData,
    map: &MapModel,
    units: &[UnitId],
    (focus, gun): (Option<Focus>, Option<UnitId>),
    dropping: bool,
) -> Vec<UnitId> {
    let members: Vec<&UnitObs> = units
        .iter()
        .filter_map(|id| mine(observation, *id))
        .collect();
    let target = focus
        .filter(|focus| !dropping && gun.is_none_or(|gun| focus.unit() == Some(gun)))
        .and_then(|focus| focus.sighted(observation));
    let enemy = match target {
        Some(Sighted::Unit(enemy)) if !enemy.kind.stats().weapons.is_empty() => enemy,
        Some(structure @ Sighted::Structure(_)) => {
            return members
                .iter()
                .filter(|unit| structure.reached_from(map, unit, unit.tile))
                .map(|unit| unit.id)
                .collect();
        }
        _ => return Vec::new(),
    };
    let mut engaged = closers(observation, map, &members, enemy);
    engaged.extend(shooters(map, &members, enemy));
    engaged.sort_unstable();
    engaged.dedup();
    engaged
}

/// The squared distance between two units' tile centres, as a shot measures
/// it.
fn distance_sq(unit: &UnitObs, enemy: &UnitObs) -> Fx {
    let dx = Fx::from_num(unit.tile.x - enemy.tile.x);
    let dy = Fx::from_num(unit.tile.y - enemy.tile.y);
    dx * dx + dy * dy
}

/// Whether `enemy` stands near a member and can hit one.
fn threatens(enemy: &UnitObs, members: &[&UnitObs]) -> bool {
    let stats = enemy.kind.stats();
    members.iter().any(|unit| {
        let domain = unit.body_domain();
        unit.tile.chebyshev(enemy.tile) <= FOCUS_TILES
            && (stats
                .weapons
                .iter()
                .any(|weapon| weapon.targets.covers(domain))
                || (stats.demolition.is_some() && domain == Domain::Ground))
    })
}

/// The members that already reach `enemy`, by id: in a straight line between
/// tile centres that terrain does not stop, as the simulation measures a
/// shot, from the enemy's ground unless they fly. The rest keep their own
/// orders.
fn shooters(map: &MapModel, members: &[&UnitObs], enemy: &UnitObs) -> Vec<UnitId> {
    let domain = enemy.body_domain();
    let mut shooters = Vec::new();
    for unit in members {
        let mut weapons = unit
            .kind
            .stats()
            .weapons
            .iter()
            .filter(|weapon| weapon.targets.covers(domain))
            .peekable();
        if weapons.peek().is_none() {
            continue;
        }
        let walks = unit.kind.stats().domain == Domain::Ground;
        let ground = map.component(unit.tile);
        if walks && (ground.is_none() || map.component(enemy.tile) != ground) {
            continue;
        }
        let distance_sq = distance_sq(unit, enemy);
        let shooter = unit.kind.stats().domain;
        let reaches = weapons.any(|weapon| {
            distance_sq <= weapon.range * weapon.range
                && distance_sq >= weapon.minimum_range * weapon.minimum_range
                && map.clear_shot(
                    unit.tile.center(),
                    enemy.tile.center(),
                    (unit.tile, enemy.tile),
                    Shot::of(weapon, shooter, domain),
                )
        });
        if reaches {
            shooters.push(unit.id);
        }
    }
    shooters
}

#[cfg(test)]
mod tests;
