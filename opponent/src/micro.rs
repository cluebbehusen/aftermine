//! The top rung's handling of its fighting units one at a time: stepping out
//! of an incoming shell's blast, and keeping out of a slower, shorter-reaching
//! enemy's reach while a weapon reloads. Nothing here persists between
//! decisions.

use crate::decision::Ledger;
use crate::frame::{HomeFrame, doubled};
use crate::map::MapModel;
use crate::missions::{Back, Duty, Member, Sighted};
use aftermine_sim::observation::{ObservationData, UnitObs};
use aftermine_sim::scenario::BotDifficulty;
use aftermine_sim::stats::{BuildingKind, Domain, UnitKind};
use aftermine_sim::{AttackTarget, Command};
use chassis::fx::{Fx, Vec2Fx};
use chassis::grid::TilePos;

/// Whether a machine of `kind` fires while it moves away on an Advance: an
/// unbraced gun on a turret, or a flier that fires without turning to face
/// its target.
pub(crate) fn fires_moving(kind: UnitKind) -> bool {
    let stats = kind.stats();
    stats.can_fight()
        && stats.brace.is_none()
        && (kind.has_ground_turret()
            || (stats.domain == Domain::Air
                && stats.cruise_turn_rate == 0
                && !stats.weapons.is_empty()))
}

/// Half a tile: observations give tiles, not positions.
const TILE_SLACK: Fx = Fx::lit("0.5");

/// Whether a seat handles its fighting units one at a time: steps them out
/// of shell blasts and keeps its range while reloading. A difficulty limit
/// on execution.
pub(crate) fn handles(difficulty: BotDifficulty) -> bool {
    difficulty == BotDifficulty::Prime
}

/// A unit micro may move: a member of a mission fighting or on the move,
/// with its duty, or an idle unit with none.
#[derive(Clone, Copy)]
struct Fighter<'a> {
    unit: &'a UnitObs,
    duty: Option<Duty<'a>>,
    /// The mission holding it, if any.
    mission: Option<u64>,
}

impl<'a> Fighter<'a> {
    /// The focus its mission's fight shoots, if any.
    fn focus(self) -> Option<Sighted<'a>> {
        match self.duty {
            Some(Duty::Fight { focus, .. }) => focus,
            _ => None,
        }
    }

    /// How it goes back after a step: on its mission's way, else to where
    /// it stood.
    fn back(self) -> Back {
        match self.duty {
            Some(Duty::Fight { back, .. } | Duty::March(back)) => back,
            None => Back::Hunt(self.unit.tile),
        }
    }

    /// Whether it is in a fight or idle, rather than on the move.
    fn fighting(self) -> bool {
        !matches!(self.duty, Some(Duty::March(_)))
    }
}

/// Steps own fighting units out of incoming shells' blasts, then keeps
/// ranged ones out of slower, shorter-reaching enemies' reach while they
/// reload. A unit given an order this decision keeps it, and one moved here
/// takes no later order this decision.
pub(crate) fn act(
    (observation, map, frame): (&ObservationData, &MapModel, HomeFrame),
    members: &[Member],
    interval: u64,
    ledger: &mut Ledger,
) {
    let ordered = ledger.ordered_units();
    let fighters: Vec<Fighter> = observation
        .my_units
        .iter()
        .filter(|unit| !unit.kind.stats().weapons.is_empty() && unit.kind.stats().harvest.is_none())
        .filter(|unit| {
            ordered.binary_search(&unit.id).is_err()
                && !ledger.aside(unit.id)
                && !ledger.stuck(unit.id)
                && !ledger.docked(unit.id)
        })
        .filter_map(
            |unit| match members.binary_search_by_key(&unit.id, |member| member.unit) {
                Ok(index) => Some(Fighter {
                    unit,
                    duty: Some(members[index].duty),
                    mission: Some(members[index].mission),
                }),
                Err(_) => unit.idle.then_some(Fighter {
                    unit,
                    duty: None,
                    mission: None,
                }),
            },
        )
        .collect();
    dodge((observation, map, frame), &fighters, ledger);
    kite((observation, map, frame), &fighters, interval, ledger);
    spread((observation, map, frame), (&fighters, members), ledger);
}

fn centre(tile: TilePos) -> Vec2Fx {
    Vec2Fx::new(
        Fx::from_num(tile.x) + TILE_SLACK,
        Fx::from_num(tile.y) + TILE_SLACK,
    )
}

fn apart(a: TilePos, b: TilePos) -> Fx {
    (centre(a) - centre(b)).length()
}

/// The widest blast of any shell a unit or structure fires.
fn widest_blast() -> Fx {
    let units = UnitKind::ALL.iter().flat_map(|kind| kind.stats().weapons);
    let structures = BuildingKind::ALL
        .iter()
        .flat_map(|kind| kind.tiers())
        .flat_map(|tier| tier.weapons);
    units
        .chain(structures)
        .filter(|weapon| weapon.projectile.is_some())
        .filter_map(|weapon| weapon.splash)
        .max()
        .unwrap_or(Fx::ZERO)
}

/// Tiles within which an enemy in sight that could hit a unit counts as in
/// its fight, a computation bound on whom it must outrun to leave.
const FIGHT_TILES: i32 = 6;

/// Whether `unit` outruns every armed enemy in sight in its fight that could
/// hit it: each strictly slower.
pub(crate) fn outpaces(observation: &ObservationData, unit: &UnitObs) -> bool {
    let domain = unit.body_domain();
    let speed = unit.kind.stats().speed;
    observation.enemy_units.iter().all(|enemy| {
        range_against(enemy.kind, domain).is_none()
            || enemy.tile.chebyshev(unit.tile) > FIGHT_TILES
            || enemy.kind.stats().speed < speed
    })
}

/// The longest reach of `kind`'s weapons against `domain`, if any hits it.
fn range_against(kind: UnitKind, domain: Domain) -> Option<(usize, Fx)> {
    kind.stats()
        .weapons
        .iter()
        .enumerate()
        .filter(|(_, weapon)| weapon.targets.covers(domain))
        .map(|(slot, weapon)| (slot, weapon.range))
        .max_by_key(|(_, range)| *range)
}

/// Ticks a brace takes to deploy again after its gun moves.
fn redeploy(kind: UnitKind) -> u32 {
    kind.stats()
        .brace
        .map_or(0, |brace| u32::from(brace.deploy_ticks))
}

/// Ticks `unit` takes to walk to `tile`, rounded up.
fn walk_ticks(unit: &UnitObs, tile: TilePos) -> u32 {
    let speed = unit.kind.stats().speed;
    if speed <= Fx::ZERO {
        return u32::MAX;
    }
    (apart(unit.tile, tile) / speed).ceil().to_num::<u32>()
}

/// The tiles within `span` of `unit` it could stand on: on its ground and
/// open as far as the seat knows for a walker, inside the map for a flier.
fn stands<'a>(
    (observation, map): (&'a ObservationData, &'a MapModel),
    unit: &'a UnitObs,
    span: i32,
) -> impl Iterator<Item = TilePos> + 'a {
    let walks = unit.body_domain() == Domain::Ground;
    let ground = map.component(unit.tile);
    (-span..=span)
        .flat_map(move |dy| (-span..=span).map(move |dx| unit.tile.offset(dx, dy)))
        .filter(move |tile| {
            if walks {
                ground.is_some()
                    && map.component(*tile) == ground
                    && crate::crush::open(observation, *tile)
            } else {
                (0..observation.map_width).contains(&tile.x)
                    && (0..observation.map_height).contains(&tile.y)
            }
        })
}

/// Moves `fighter` to `goal`, a turreted gun firing on the way, then back:
/// onto `target`, else on its way. False once the allowance has no room for
/// both orders.
fn step(
    fighter: Fighter,
    goal: TilePos,
    target: Option<AttackTarget>,
    ledger: &mut Ledger,
) -> bool {
    if ledger.room() < 2 {
        return false;
    }
    let units = vec![fighter.unit.id];
    ledger.order(if fighter.unit.kind.has_ground_turret() {
        Command::Advance {
            units: units.clone(),
            goal,
            queue: false,
        }
    } else {
        Command::Run {
            units: units.clone(),
            goal,
            queue: false,
        }
    });
    ledger.order(match target {
        Some(target) => Command::Attack {
            units,
            target,
            queue: true,
        },
        None => fighter.back().order(units),
    });
    ledger.step_aside(fighter.unit.id);
    true
}

/// Steps each walking fighter standing within the blast of a shell the seat
/// sees coming down out of every such blast, most urgent first: to the
/// nearest tile clear of them all, preferring one from which it still
/// reaches its focus. A gun with no turret, which cannot fire on the move,
/// stays to shoot unless its reload, and its brace, outlast the step or
/// nothing is in its reach.
fn dodge(
    (observation, map, frame): (&ObservationData, &MapModel, HomeFrame),
    fighters: &[Fighter],
    ledger: &mut Ledger,
) {
    if observation.incoming_shells.is_empty() {
        return;
    }
    // Each shell's blast is the widest of the guns known that could have
    // fired it, else the widest any shell makes.
    let widest = widest_blast();
    let impacts: Vec<(TilePos, Fx)> = observation
        .incoming_shells
        .iter()
        .map(|impact| {
            (
                *impact,
                crate::missions::blast_at(observation, *impact).unwrap_or(widest),
            )
        })
        .collect();
    let reach = |unit: &UnitObs, blast: Fx| blast + unit.kind.stats().radius + TILE_SLACK;
    let caught = |unit: &UnitObs, tile: TilePos| {
        impacts
            .iter()
            .any(|(impact, blast)| apart(tile, *impact) <= reach(unit, *blast))
    };
    let mut endangered: Vec<(Fx, TilePos, &Fighter)> = fighters
        .iter()
        .filter(|fighter| fighter.unit.body_domain() == Domain::Ground)
        .filter(|fighter| caught(fighter.unit, fighter.unit.tile))
        .filter_map(|fighter| {
            impacts
                .iter()
                .map(|(impact, _)| (apart(fighter.unit.tile, *impact), *impact, fighter))
                .min_by_key(|(nearest, impact, _)| {
                    (
                        *nearest,
                        frame.rank(doubled(fighter.unit.tile), doubled(*impact)),
                    )
                })
        })
        .collect();
    endangered.sort_by_key(|(nearest, impact, fighter)| {
        (
            *nearest,
            frame.rank(doubled(*impact), doubled(fighter.unit.tile)),
        )
    });
    for (.., fighter) in endangered {
        let unit = fighter.unit;
        let clear = impacts
            .iter()
            .map(|(_, blast)| reach(unit, *blast))
            .max()
            .unwrap_or(Fx::ZERO);
        let focus = fighter.focus().filter(|focus| focus.hit_by(unit));
        let reaches_focus =
            |tile: TilePos| focus.is_none_or(|focus| focus.reached_from(map, unit, tile));
        let span = clear.ceil().to_num::<i32>() + 1;
        let Some(refuge) = stands((observation, map), unit, span)
            .filter(|tile| !caught(unit, *tile))
            .min_by_key(|tile| {
                (
                    !reaches_focus(*tile),
                    unit.tile.chebyshev(*tile),
                    frame.rank(doubled(unit.tile), doubled(*tile)),
                )
            })
        else {
            continue;
        };
        if !unit.kind.has_ground_turret() {
            let busy = observation.enemy_units.iter().any(|enemy| {
                range_against(unit.kind, enemy.body_domain())
                    .is_some_and(|(_, range)| apart(unit.tile, enemy.tile) <= range)
            }) || crate::missions::guns(observation)
                .any(|gun| gun.reached_from(map, unit, unit.tile));
            let waits = unit.reload[0];
            let away = walk_ticks(unit, refuge).saturating_add(redeploy(unit.kind));
            if busy && waits < away {
                continue;
            }
        }
        if !step(*fighter, refuge, focus.map(Sighted::target), ledger) {
            return;
        }
    }
}

/// Steps each ranged fighter reloading for longer than the seat takes to
/// look again back out of the reach of every armed enemy in sight that
/// could hit it by then, when each of them is no faster and reaches less
/// far: to the nearest tile clear of them from which it still reaches the
/// nearest, it then turns on that one again.
fn kite(
    (observation, map, frame): (&ObservationData, &MapModel, HomeFrame),
    fighters: &[Fighter],
    interval: u64,
    ledger: &mut Ledger,
) {
    let look = Fx::from_num(interval);
    for fighter in fighters {
        let unit = fighter.unit;
        // A badly wounded unit is going home, not back into the fight, and
        // one on the move keeps going.
        if ledger.aside(unit.id) || ledger.convalescing(unit.id) || !fighter.fighting() {
            continue;
        }
        let stats = unit.kind.stats();
        let domain = unit.body_domain();
        // Each enemy that could hit it by the next look, with how far it
        // reaches then.
        let threats: Vec<(&UnitObs, Fx)> = observation
            .enemy_units
            .iter()
            .filter_map(|enemy| {
                let (_, range) = range_against(enemy.kind, domain)?;
                let closes = range + enemy.kind.stats().speed * look + TILE_SLACK;
                (apart(unit.tile, enemy.tile) <= closes).then_some((enemy, closes))
            })
            .collect();
        let Some(&(nearest, _)) = threats.iter().min_by_key(|(enemy, _)| {
            (
                apart(unit.tile, enemy.tile),
                frame.rank(doubled(unit.tile), doubled(enemy.tile)),
            )
        }) else {
            continue;
        };
        let Some((slot, range)) = range_against(unit.kind, nearest.body_domain()) else {
            continue;
        };
        let outclassed = threats.iter().all(|(enemy, _)| {
            enemy.kind.stats().speed <= stats.speed
                && range_against(enemy.kind, domain).is_some_and(|(_, theirs)| {
                    range_against(unit.kind, enemy.body_domain())
                        .is_some_and(|(_, ours)| theirs < ours)
                })
        });
        let waits = unit.reload[slot];
        if !outclassed || u64::from(waits) <= interval {
            continue;
        }
        // A braced gun pays its brace again once it stops.
        let braced = redeploy(unit.kind);
        let span = range.ceil().to_num::<i32>() + 1;
        let Some(goal) = stands((observation, map), unit, span)
            .filter(|tile| {
                threats
                    .iter()
                    .all(|(enemy, closes)| apart(*tile, enemy.tile) > *closes)
            })
            .min_by_key(|tile| {
                (
                    apart(*tile, nearest.tile) > range - TILE_SLACK,
                    walk_ticks(unit, *tile) > waits,
                    unit.tile.chebyshev(*tile),
                    frame.rank(doubled(unit.tile), doubled(*tile)),
                )
            })
        else {
            continue;
        };
        if braced > 0 && walk_ticks(unit, goal).saturating_add(braced) > waits {
            continue;
        }
        if !step(*fighter, goal, Some(AttackTarget::Unit(nearest.id)), ledger) {
            return;
        }
    }
}

/// A splash gun the seat knows of: where it stands or its shell lands,
/// doubled, how far it reaches and moves, and how wide its blast is.
#[derive(Clone, Copy)]
struct Splash {
    at: (i64, i64),
    reach: Fx,
    speed: Fx,
    blast: Fx,
}

/// The splash guns the seat knows of: enemy machines in sight with a ground
/// blast, known enemy batteries, and shells seen coming.
fn splashes(observation: &ObservationData) -> Vec<Splash> {
    let ground_blast = |weapons: &[aftermine_sim::stats::WeaponStats]| {
        weapons
            .iter()
            .filter(|weapon| weapon.targets.ground)
            .filter_map(|weapon| weapon.splash.map(|blast| (weapon.range, blast)))
            .max_by_key(|(_, blast)| *blast)
    };
    let units = observation.enemy_units.iter().filter_map(|enemy| {
        let (reach, blast) = ground_blast(enemy.kind.stats().weapons)?;
        Some(Splash {
            at: doubled(enemy.tile),
            reach,
            speed: enemy.kind.stats().speed,
            blast,
        })
    });
    let batteries = observation
        .enemy_buildings
        .iter()
        .filter(|building| building.built || !building.seen)
        .filter_map(|building| {
            let (reach, blast) = ground_blast(building.kind.tier_stats(building.tier).weapons)?;
            Some(Splash {
                at: crate::frame::footprint_centre(building.kind, building.anchor),
                reach,
                speed: Fx::ZERO,
                blast,
            })
        });
    let widest = widest_blast();
    let shells = observation.incoming_shells.iter().map(|impact| Splash {
        at: doubled(*impact),
        reach: Fx::ZERO,
        speed: Fx::ZERO,
        blast: crate::missions::blast_at(observation, *impact).unwrap_or(widest),
    });
    units.chain(batteries).chain(shells).collect()
}

/// The open tile on `ground` nearest `tile`, within a tile of it.
fn snap(
    (observation, map, frame): (&ObservationData, &MapModel, HomeFrame),
    tile: TilePos,
    ground: Option<u32>,
) -> Option<TilePos> {
    (-1..=1)
        .flat_map(|dy| (-1..=1).map(move |dx| tile.offset(dx, dy)))
        .filter(|at| ground.is_some() && map.component(*at) == ground)
        .filter(|at| crate::crush::open(observation, *at))
        .min_by_key(|at| (tile.chebyshev(*at), frame.rank(doubled(tile), doubled(*at))))
}

/// The distance between a tile's centre and a doubled point.
fn from_point(tile: TilePos, point: (i64, i64)) -> Fx {
    let at = doubled(tile);
    let (dx, dy) = (at.0 - point.0, at.1 - point.1);
    Fx::from_num(dx * dx + dy * dy).sqrt() / 2
}

/// The ring radius about a tile that holds `count` units standing one to a
/// tile.
fn ring_holding(count: usize) -> i32 {
    let mut radius = 0;
    while usize::try_from((2 * radius + 1) * (2 * radius + 1)).unwrap_or(usize::MAX) < count {
        radius += 1;
    }
    radius
}

/// Splits each bunch of a mission's members standing idle on the ground,
/// fighting or on the move, that one blast of a splash gun able to reach it
/// soon could catch too many of, into groups set apart farther than the
/// blast across the gun's line, each told its mission's own way there. Its
/// groups are as many as fit within gathering distance of the bunch's
/// middle, so the force still counts as together, and as the allowance has
/// half its room for; members walking apart or already ordered this
/// decision are left as they are, so a bunch spread once stands spread.
fn spread(
    (observation, map, frame): (&ObservationData, &MapModel, HomeFrame),
    (fighters, members): (&[Fighter], &[Member]),
    ledger: &mut Ledger,
) {
    let splashes = splashes(observation);
    if splashes.is_empty() {
        return;
    }
    let mut missions: Vec<u64> = fighters
        .iter()
        .filter(|fighter| fighter.duty.is_some())
        .filter_map(|fighter| fighter.mission)
        .collect();
    missions.sort_unstable();
    missions.dedup();
    for mission in missions {
        let bunch: Vec<&Fighter> = fighters
            .iter()
            .filter(|fighter| fighter.mission == Some(mission))
            .filter(|fighter| {
                fighter.unit.idle
                    && fighter.unit.body_domain() == Domain::Ground
                    && !ledger.aside(fighter.unit.id)
            })
            .collect();
        let Some(first) = bunch.first() else {
            continue;
        };
        let ground = map.component(first.unit.tile);
        let bunch: Vec<&Fighter> = bunch
            .into_iter()
            .filter(|fighter| map.component(fighter.unit.tile) == ground)
            .collect();
        let slowest = bunch
            .iter()
            .map(|fighter| fighter.unit.kind.stats().speed)
            .min()
            .unwrap_or(Fx::ZERO);
        if bunch.len() < 2 || slowest <= Fx::ZERO {
            continue;
        }
        let soon = Fx::from_num(crate::missions::GATHER_TILES) / slowest;
        let near = |splash: &Splash| {
            bunch.iter().any(|fighter| {
                from_point(fighter.unit.tile, splash.at)
                    <= splash.reach + splash.speed * soon + splash.blast + TILE_SLACK
            })
        };
        let middle = {
            let n = i64::try_from(bunch.len()).unwrap_or(1);
            let (x, y) = bunch.iter().fold((0, 0), |(x, y), fighter| {
                let at = doubled(fighter.unit.tile);
                (x + at.0, y + at.1)
            });
            (x / n, y / n)
        };
        let Some(threat) = splashes
            .iter()
            .filter(|splash| near(splash))
            .min_by_key(|splash| {
                let (dx, dy) = (splash.at.0 - middle.0, splash.at.1 - middle.1);
                (dx * dx + dy * dy, frame.rank(middle, splash.at))
            })
        else {
            continue;
        };
        let hull = bunch
            .iter()
            .map(|fighter| aftermine_sim::stats::hull_excess(fighter.unit.kind.stats().radius))
            .max()
            .unwrap_or(Fx::ZERO);
        let caught_within = threat.blast + hull + TILE_SLACK;
        // How many of the mission's members on this ground share the
        // groups, and how many groups fit.
        let total = members
            .iter()
            .filter(|member| member.mission == mission)
            .filter_map(|member| {
                observation
                    .my_units
                    .iter()
                    .find(|unit| unit.id == member.unit)
            })
            .filter(|unit| map.component(unit.tile) == ground)
            .count()
            .max(bunch.len());
        let room = usize::try_from(ledger.room()).unwrap_or(0);
        let cap = total.min(usize::try_from(ledger.allowance() / 2).unwrap_or(0));
        let gather = Fx::from_num(crate::missions::GATHER_TILES);
        let layout = (2..=cap).rev().find_map(|groups| {
            let size = total.div_ceil(groups);
            let ring = ring_holding(size);
            let apart = (caught_within * 2 + Fx::from_num(2 * ring)).ceil() + Fx::ONE;
            let span = apart * Fx::from_num(groups - 1) / 2 + Fx::from_num(ring);
            (span <= gather).then_some((groups, size, apart))
        });
        let Some((_, size, apart_by)) = layout else {
            continue;
        };
        let packed = bunch
            .iter()
            .map(|fighter| {
                bunch
                    .iter()
                    .filter(|other| apart(fighter.unit.tile, other.unit.tile) <= caught_within)
                    .count()
            })
            .max()
            .unwrap_or(0);
        if packed <= size {
            continue;
        }
        // Across the gun's line, through the bunch's middle.
        let (lx, ly) = (threat.at.0 - middle.0, threat.at.1 - middle.1);
        let across = Vec2Fx::new(Fx::from_num(-ly), Fx::from_num(lx));
        let length = across.length();
        if length <= Fx::ZERO {
            continue;
        }
        let across = Vec2Fx::new(across.x / length, across.y / length);
        let mut order: Vec<&&Fighter> = bunch.iter().collect();
        order.sort_by_key(|fighter| {
            let at = doubled(fighter.unit.tile);
            let along =
                Fx::from_num(at.0 - middle.0) * across.x + Fx::from_num(at.1 - middle.1) * across.y;
            (along, frame.rank(middle, at), fighter.unit.id)
        });
        let groups = order.len().div_ceil(size);
        if room < groups {
            continue;
        }
        let base = order.len() / groups;
        let extra = order.len() % groups;
        // Sizes even from both ends, the odd one in the middle.
        let sizes: Vec<usize> = (0..groups)
            .map(|index| {
                let from_end = index.min(groups - 1 - index);
                let twice = 2 * from_end + usize::from(index > groups - 1 - index);
                base + usize::from(twice < extra)
            })
            .collect();
        if sizes.iter().sum::<usize>() != order.len() {
            continue;
        }
        let centre = Vec2Fx::new(Fx::from_num(middle.0) / 2, Fx::from_num(middle.1) / 2);
        let goals: Option<Vec<TilePos>> = (0..groups)
            .map(|index| {
                let offset = Fx::from_num(
                    2 * i32::try_from(index).unwrap_or(0) - i32::try_from(groups).unwrap_or(0) + 1,
                ) * apart_by
                    / 2;
                let point = centre + Vec2Fx::new(across.x * offset, across.y * offset);
                snap(
                    (observation, map, frame),
                    TilePos::containing(point),
                    ground,
                )
            })
            .collect();
        let Some(goals) = goals else {
            continue;
        };
        let mut start = 0;
        for (goal, count) in goals.into_iter().zip(sizes) {
            let group: Vec<&&Fighter> = order[start..start + count].to_vec();
            start += count;
            let units: Vec<aftermine_sim::UnitId> = {
                let mut units: Vec<_> = group.iter().map(|fighter| fighter.unit.id).collect();
                units.sort_unstable();
                units
            };
            let command = match group[0].back() {
                Back::Hunt(_) => Command::Hunt {
                    units: units.clone(),
                    goal,
                    queue: false,
                },
                Back::Advance(_) => Command::Advance {
                    units: units.clone(),
                    goal,
                    queue: false,
                },
                Back::Run(_) => Command::Run {
                    units: units.clone(),
                    goal,
                    queue: false,
                },
            };
            if !ledger.order(command) {
                return;
            }
            for unit in units {
                ledger.step_aside(unit);
            }
        }
    }
}

#[cfg(test)]
mod tests;
