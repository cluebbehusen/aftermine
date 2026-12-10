//! Occupied work and firing positions share admission and yielding.
use super::reach;
use super::spatial::UnitIndex;
use crate::{State, Unit, UnitId};
use chassis::fx::{Fx, Vec2Fx};
use chassis::grid::TilePos;
use std::collections::BTreeSet;

/// How a body standing still in reach meets its work or target. Bodies
/// in contact pack close beside their own side, as a crew round a node or
/// cutters round a structure. A body firing from range keeps every body
/// at full spacing: a firing line packed that tight draws each hull over
/// the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Post {
    Contact,
    Ranged,
}

/// How close two bodies may stand, each at its post if it holds one.
/// Bodies of one seat pack only where one of them is in contact and
/// neither fires from range, so a worker still reaches a packed position
/// past a crewmate that is not working yet.
pub(crate) fn spacing(
    (a, a_post): (&Unit, Option<Post>),
    (b, b_post): (&Unit, Option<Post>),
) -> Fx {
    let distance = a.kind.stats().radius + b.kind.stats().radius;
    let packed = a.player == b.player
        && (a_post == Some(Post::Contact) || b_post == Some(Post::Contact))
        && a_post != Some(Post::Ranged)
        && b_post != Some(Post::Ranged);
    if packed {
        distance * crate::stats::RULES.contact_compression
    } else {
        distance
    }
}

/// Whether a body at its post already holds each of `points`, so none is
/// left for the asking unit. `index` holds the bodies as they stand now.
pub(in crate::tick) fn all_held(
    state: &State,
    index: &UnitIndex,
    asker: (UnitId, Post),
    center: Vec2Fx,
    points: &[Vec2Fx],
) -> bool {
    let reach = points
        .iter()
        .map(|&point| (point - center).length())
        .max()
        .unwrap_or(Fx::ZERO);
    let pressure = Pressure::new(state, index, asker, center, reach);
    !points.is_empty()
        && points
            .iter()
            .all(|&point| pressure.rank(point, false).0 > 0)
}

/// Whether another body works or arrives at `point` before the asking
/// unit may hold it at its post. `index` holds the bodies as they stand now.
pub(in crate::tick) fn claimed(
    state: &State,
    index: &UnitIndex,
    asker: (UnitId, Post),
    point: Vec2Fx,
    retained: bool,
) -> bool {
    let pressure = Pressure::new(state, index, asker, point, Fx::ZERO);
    let (occupied, _, arriving) = pressure.rank(point, retained);
    occupied > 0 || arriving > 0
}

struct Neighbor {
    pos: Vec2Fx,
    destination: Option<Vec2Fx>,
    spacing: Fx,
    post: Option<Post>,
    /// For a unit of the same seat, whether its id comes first; unit ids
    /// order different seats unevenly, so they never rank across seats.
    earlier: Option<bool>,
}
struct Pressure {
    /// Where the asking unit stands.
    origin: Vec2Fx,
    neighbors: Vec<Neighbor>,
}

impl Pressure {
    /// The neighbors that can affect [`rank`](Self::rank) at any point
    /// within `reach` of `center`. A neighbor counts only through a body or
    /// a destination closer to the point than their spacing, and a counted
    /// destination lies within [`crate::stats::Rules::arrival_window`] of its body, so a body
    /// farther than `reach` plus both from `center` never counts.
    ///
    /// `index` must hold the bodies where they stand now. Only the tiles
    /// within that distance of `center`, for the widest body, are walked,
    /// in the index's order: [`rank`](Self::rank) only counts, so the order
    /// of the neighbors never matters.
    fn new(
        state: &State,
        index: &UnitIndex,
        (id, post): (UnitId, Post),
        center: Vec2Fx,
        reach: Fx,
    ) -> Self {
        let unit = state.unit(id).expect("position owner");
        let window = reach
            + unit.kind.stats().radius
            + index.widest()
            + crate::stats::RULES.arrival_window
            + const { Fx::lit("0.125") };
        let low = TilePos::containing(center - Vec2Fx::new(window, window));
        let high = TilePos::containing(center + Vec2Fx::new(window, window));
        Self {
            origin: unit.pos,
            neighbors: (low.y..=high.y)
                .flat_map(|y| index.row_span(y, low.x, high.x))
                .map(|&(_, slot)| &state.units()[slot])
                .filter(|other| {
                    other.id != id
                        && other.hp > 0
                        && !state.hostile(other.player, unit.player)
                        && other.domain() == unit.domain()
                })
                .filter(|other| {
                    // Margin for fixed-point rounding in the squared distances.
                    let bound = reach
                        + unit.kind.stats().radius
                        + other.kind.stats().radius
                        + crate::stats::RULES.arrival_window
                        + const { Fx::lit("0.0625") };
                    other.pos.dist_sq(center) < bound * bound
                })
                .map(|other| {
                    let destination = other
                        .path
                        .as_ref()
                        .map(|path| path.final_point.unwrap_or(path.goal.center()))
                        .filter(|&point| {
                            other.pos.dist_sq(point)
                                <= crate::stats::RULES.arrival_window
                                    * crate::stats::RULES.arrival_window
                        });
                    let other_post = self::post(state, other);
                    Neighbor {
                        pos: other.pos,
                        destination,
                        spacing: spacing((unit, Some(post)), (other, other_post)),
                        post: other_post,
                        earlier: (other.player == unit.player).then_some(other.id < id),
                    }
                })
                .collect(),
        }
    }
    /// Whether `other`, arriving at `destination`, outranks the asking
    /// unit's claim on `point`: the unit nearer its own position keeps it.
    /// Measuring each unit against its own position gives every ally a
    /// single rank, so two overlapping claims never each outrank the other
    /// and no cycle of units yields to the next. An exact tie goes to the
    /// earlier unit of one seat; across seats both yield, since nothing
    /// seat-fair separates them.
    fn precedes(&self, other: &Neighbor, destination: Vec2Fx, point: Vec2Fx) -> bool {
        let (theirs, ours) = (other.pos.dist_sq(destination), self.origin.dist_sq(point));
        theirs < ours || (theirs == ours && other.earlier.unwrap_or(true))
    }

    fn rank(&self, point: Vec2Fx, retained: bool) -> (usize, usize, usize) {
        let mut occupied = 0;
        let mut arriving = 0;
        let mut bodies = 0;
        for other in &self.neighbors {
            let distance = other.spacing * other.spacing;
            bodies += usize::from(point.dist_sq(other.pos) < distance);
            occupied += usize::from(other.post.is_some() && point.dist_sq(other.pos) < distance);
            arriving += usize::from(other.destination.is_some_and(|destination| {
                point.dist_sq(destination) < distance
                    && (!retained || self.precedes(other, destination, point))
            }));
        }
        (occupied, bodies, arriving)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Position {
    pub goal: chassis::grid::TilePos,
    pub point: Vec2Fx,
}

/// Puts `unit`'s candidate positions for meeting the footprint at `anchor`
/// in their geometric tie order: [`crate::geometry::stance_rank`] in the
/// frame of the unit's approach to the footprint.
pub(in crate::tick) fn sort_stances(
    state: &State,
    unit: &Unit,
    (anchor, size): (TilePos, (i32, i32)),
    candidates: &mut [Position],
) {
    let from = unit.tile();
    let frame = super::rect_approach_origin(state, unit.player, from, anchor, size);
    candidates.sort_by_key(|candidate| {
        crate::geometry::stance_rank(
            unit.pos,
            (from, frame),
            (anchor, size),
            (candidate.goal, candidate.point),
        )
    });
}

/// Callers supply legal candidates in their geometric tie order and their own route predicate.
pub(in crate::tick) fn choose(
    state: &State,
    index: &UnitIndex,
    asker: (UnitId, Post),
    candidates: Vec<Position>,
    center: Vec2Fx,
    open: impl Fn(chassis::grid::TilePos) -> bool,
    route: impl FnMut(chassis::grid::TilePos) -> Option<Vec<chassis::grid::TilePos>>,
) -> Option<crate::state::PathFollow> {
    choose_admitted(
        state,
        index,
        asker,
        candidates,
        center,
        open,
        |_| true,
        route,
    )
}

/// [`choose`] among the `candidates` that `admit` accepts, for an
/// admission test too costly to run on every candidate: it runs in the
/// chooser's order on those it reaches, and on all of them before any
/// waiting position is derived. Ranks and their order are those of the
/// admitted candidates alone, since ranking is pure and the sorts keep ties
/// in order.
#[allow(clippy::too_many_arguments)]
pub(in crate::tick) fn choose_admitted(
    state: &State,
    index: &UnitIndex,
    (id, post): (UnitId, Post),
    mut candidates: Vec<Position>,
    center: Vec2Fx,
    open: impl Fn(chassis::grid::TilePos) -> bool,
    admit: impl Fn(&Position) -> bool,
    mut route: impl FnMut(chassis::grid::TilePos) -> Option<Vec<chassis::grid::TilePos>>,
) -> Option<crate::state::PathFollow> {
    let unit = state.unit(id).expect("position owner");
    let push = unit.kind.stats().radius * 2 + crate::stats::RULES.waiting_clearance;
    // Waiting positions sit at most `push` beyond the candidates. A reach
    // that also covers candidates later refused ranks every point alike.
    let reach = candidates
        .iter()
        .map(|candidate| (candidate.point - center).length())
        .max()
        .unwrap_or(Fx::ZERO)
        + push;
    let pressure = Pressure::new(state, index, (id, post), center, reach);
    candidates.sort_by_cached_key(|candidate| pressure.rank(candidate.point, false));
    let first = candidates.iter().position(&admit);
    candidates.drain(..first.unwrap_or(candidates.len()));
    // Every candidate after the first still awaits admission.
    let mut pending = true;
    if candidates
        .first()
        .is_some_and(|candidate| pressure.rank(candidate.point, false).0 > 0)
    {
        let mut first = true;
        candidates.retain(|candidate| std::mem::take(&mut first) || admit(candidate));
        pending = false;
        let mut waiting = candidates.clone();
        for candidate in &mut waiting {
            let outward = candidate.point - center;
            if outward != Vec2Fx::ZERO {
                candidate.point += outward * (push / outward.length());
                candidate.goal = crate::geometry::work_tile(candidate.point, unit.pos, center);
            }
        }
        waiting.retain(|candidate| {
            crate::geometry::circle_clear(candidate.point, unit.kind.stats().radius, &open)
        });
        waiting.sort_by_cached_key(|candidate| {
            (
                pressure.rank(candidate.point, false),
                unit.pos.dist_sq(candidate.point),
            )
        });
        if !waiting.is_empty() {
            candidates = waiting;
        }
    }
    let (width, height) = (state.map().width(), state.map().height());
    let mut failed = BTreeSet::new();
    let mut reachable = None;
    for (at, candidate) in candidates.into_iter().enumerate() {
        if pending && at > 0 && !admit(&candidate) {
            continue;
        }
        if failed.contains(&candidate.goal) {
            continue;
        }
        if failed.len() == 4 && reachable.is_none() {
            let labels = chassis::path::cardinal_components(width, height, &open);
            let set = reach::label_set(
                &|tile| reach::label_at(&labels, width, height, tile),
                unit.tile(),
            );
            reachable = Some((labels, set));
        }
        if reachable.as_ref().is_some_and(|(labels, set)| {
            !reach::within(set, reach::label_at(labels, width, height, candidate.goal))
        }) {
            continue;
        }
        if let Some(mut waypoints) = route(candidate.goal) {
            if waypoints.is_empty() {
                waypoints.push(candidate.goal);
            }
            return Some(crate::state::PathFollow {
                final_point: Some(candidate.point),
                ..crate::state::PathFollow::to(candidate.goal, waypoints)
            });
        }
        failed.insert(candidate.goal);
    }
    None
}
/// The post `unit` holds where it stands, if it is stopped in reach of
/// its work or of a target it can hit.
pub(crate) fn post(state: &State, unit: &Unit) -> Option<Post> {
    if unit.kind.stats().turn_rate > 0 || !unit.work_stopped() {
        return None;
    }
    if unit.unloading().is_some() {
        return Some(Post::Contact);
    }
    if let Some(patient) = unit.order.torch() {
        return state
            .unit(patient)
            .is_some_and(|p| p.work_stopped() && unit.in_repair_reach(p))
            .then_some(Post::Contact);
    }
    match unit.order {
        crate::Order::Harvest {
            node,
            withdrawing: false,
            ..
        } => (unit
            .kind
            .stats()
            .harvest
            .is_some_and(|h| unit.carrying() < h.capacity)
            && unit.in_work_reach(node, (1, 1)))
        .then_some(Post::Contact),
        crate::Order::Build { site } => state
            .in_building_work_reach(unit, site)
            .then_some(Post::Contact),
        crate::Order::Repair { building }
        | crate::Order::Salvage { building }
        | crate::Order::Tend {
            weld: Some(crate::Target::Building(building)),
            ..
        } => state
            .in_building_work_reach(unit, building)
            .then_some(Post::Contact),
        crate::Order::Retire { crucible, .. } => state
            .building(crucible)
            .is_some_and(|b| {
                unit.pos.dist_sq(b.closest_point_to(unit.pos))
                    <= crate::stats::RULES.retire_reach * crate::stats::RULES.retire_reach
            })
            .then_some(Post::Contact),
        crate::Order::Attack { target, .. } => state
            .attack_view(unit.player, target)
            .is_some_and(|view| {
                let aim = match view.entity {
                    Some(crate::Target::Building(id))
                        if unit.kind.stats().contact_reach.is_some() =>
                    {
                        state.building(id).map_or(view.position, |b| {
                            state.contact_surface(b).closest(unit.pos)
                        })
                    }
                    _ => view.aim_from(unit.pos),
                };
                unit.kind.stats().weapons.iter().any(|w| {
                    let range = super::brain::unit_weapon_reach(state, unit.kind, view.entity, w);
                    w.targets.covers(view.domain)
                        && unit.pos.dist_sq(aim) <= range * range
                        && unit.pos.dist_sq(aim) >= w.minimum_range * w.minimum_range
                        && super::fire::clear_line(
                            state,
                            super::fire::Fire::of(w),
                            super::fire::ShotEnd::new(unit.pos, unit.domain()),
                            super::fire::ShotEnd::new(aim, view.domain).on(view.footing()),
                            super::fire::Landing::Checked,
                        )
                })
            })
            .then_some(if unit.kind.stats().contact_reach.is_some() {
                Post::Contact
            } else {
                Post::Ranged
            }),
        _ => None,
    }
}

pub(crate) fn standable(state: &State, unit: &Unit, point: Vec2Fx) -> bool {
    crate::geometry::circle_clear(point, unit.kind.stats().radius, |tile| {
        state.passable_for(unit.domain(), tile)
    })
}

#[cfg(test)]
mod tests;
