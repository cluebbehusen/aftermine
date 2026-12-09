//! Bounded final approaches shared by building work and contact weapons.
use super::locomotion::approach_rect;
use super::*;
use crate::stats::Domain;
use crate::tick::crowding;
use crate::tick::spatial::UnitIndex;
use chassis::fx::{Fx, Vec2Fx};
use chassis::grid::{TilePos, as_index, cell_count};

pub(super) fn approach(
    state: &mut State,
    index: &UnitIndex,
    id: UnitId,
    building: BuildingId,
) -> bool {
    let b = state.building(building).expect("live target");
    let (anchor, size) = (b.anchor, b.kind.size());
    let unit = state.unit(id).expect("contact unit");
    let (from, pos) = (unit.tile(), unit.pos);
    if pos.dist_sq(crate::geometry::footprint_contact(pos, anchor, size))
        > const { Fx::lit("6.25") }
    {
        return approach_rect(state, id, anchor, size);
    }
    let pads = crew_pad_entries(state, unit, b);
    // A held position stays only while it is still free and admissible:
    // ground claimed beside it since it was chosen can leave the motor
    // unable to land there. A crew holds only a pad.
    if unit.path.as_ref().is_some_and(|path| {
        path.final_point.is_some_and(|point| {
            !crowding::claimed(state, index, (id, crowding::Post::Contact), point, true)
                && admissible(state, unit, b, path.goal, point)
                && pads.as_ref().is_none_or(|pads| {
                    pads.iter().any(|&entry| {
                        crate::geometry::work_tile(entry, pos, b.center()) == path.goal
                    })
                })
        })
    }) {
        return true;
    }
    // Squeezing onto or past a pad a crewmate already works from can leave a
    // body pressing on it for good, planning again every tick.
    let worked = if pads.is_some() {
        pads_at_work(state, unit, b)
    } else {
        Vec::new()
    };
    let choose = |mut candidates: Vec<crowding::Position>| {
        crowding::sort_stances(state, unit, (anchor, size), &mut candidates);
        crowding::choose_admitted(
            state,
            index,
            (id, crowding::Post::Contact),
            candidates,
            anchor.center()
                + Vec2Fx::new(Fx::from_num(size.0 - 1), Fx::from_num(size.1 - 1)) / Fx::from_num(2),
            |tile| state.passable(tile),
            |position| admits(state, unit, b, position),
            |goal| stance_route(state, unit, b, &worked, from.center(), goal),
        )
    };
    let mut stances = stance_positions(state, unit, b, pads);
    stances.retain(|stance| !worked.contains(&stance.goal));
    let path = choose(stances);
    let reachable = path.is_some();
    state.unit_mut(id).expect("contact unit").path = path;
    reachable
}

/// The positions from which `unit` may meet `b`, its crew pads or work
/// positions around the footprint, that set out from open ground. Whether
/// the motor can then land on one is [`admits`]'s question, costly enough
/// to ask only of the positions a choice reaches.
fn stance_positions(
    state: &State,
    unit: &crate::Unit,
    b: &crate::Building,
    pads: Option<Vec<Vec2Fx>>,
) -> Vec<crowding::Position> {
    let surface = state.work_surface(unit, b);
    pads.unwrap_or_else(|| {
        crate::geometry::work_positions(
            b.anchor,
            b.kind.size(),
            clearance(unit),
            unit.kind.stats().radius * crate::stats::RULES.contact_compression,
        )
    })
    .into_iter()
    .filter_map(|entry| {
        let goal = crate::geometry::work_tile(entry, unit.pos, b.center());
        state.passable(goal).then(|| crowding::Position {
            goal,
            point: surface.stance(entry, clearance(unit)),
        })
    })
    .collect()
}

/// The tiles a contact unit could set out for to meet `b`, before any
/// route or crowd is weighed.
pub(super) fn stance_goals(state: &State, unit: &crate::Unit, b: &crate::Building) -> Vec<TilePos> {
    let pads = crew_pad_entries(state, unit, b);
    stance_positions(state, unit, b, pads)
        .into_iter()
        .filter(|position| admits(state, unit, b, position))
        .map(|position| position.goal)
        .collect()
}

/// Where a crew member raising an assembly cradle stands to work: off the
/// footprint at each of its crew pads.
fn crew_pad_entries(
    state: &State,
    unit: &crate::Unit,
    site: &crate::Building,
) -> Option<Vec<Vec2Fx>> {
    let pads = state.crew_pads_for(unit, site)?;
    let gap = clearance(unit);
    Some(
        pads.iter()
            .map(|pad| {
                let x = Fx::from_num(pad.x) + Fx::lit("0.5");
                let y = if pad.y < site.anchor.y {
                    Fx::from_num(site.anchor.y) - gap
                } else {
                    Fx::from_num(pad.y) + gap
                };
                Vec2Fx::new(x, y)
            })
            .collect(),
    )
}

/// The pads of `site` where `unit`'s own crewmates already work. Only its
/// own seat's bodies count.
fn pads_at_work(state: &State, unit: &crate::Unit, site: &crate::Building) -> Vec<TilePos> {
    state
        .units()
        .iter()
        .filter(|other| {
            other.id != unit.id
                && other.hp > 0
                && other.player == unit.player
                && other.order == (Order::Build { site: site.id })
                && crowding::post(state, other).is_some()
        })
        .map(crate::Unit::tile)
        .collect()
}

/// `unit`'s route from `from` to `goal`. A crew member's route to its pad
/// goes round the cradle's other pads, where crewmates work or will, when
/// [`round_pads`] finds a way. With none it keeps the ordinary route only
/// if that crosses none of the `worked` pads: ordinary routes ignore a
/// worker's body, so a member that followed one through a crewmate at work
/// would press on it for good.
fn stance_route(
    state: &State,
    unit: &crate::Unit,
    site: &crate::Building,
    worked: &[TilePos],
    from: Vec2Fx,
    goal: TilePos,
) -> Option<Vec<TilePos>> {
    let waypoints = route(state, unit, from, goal)?;
    let Some(pads) = state.crew_pads_for(unit, site) else {
        return Some(waypoints);
    };
    let crosses = |way: &[TilePos], tiles: &[TilePos]| {
        way.iter()
            .any(|&tile| tile != goal && tiles.contains(&tile))
    };
    if !crosses(&waypoints, &pads) {
        return Some(waypoints);
    }
    round_pads(state, unit, site, &pads, from, goal)
        .or_else(|| (!crosses(&waypoints, worked)).then_some(waypoints))
}

/// A way from `from` to `goal`, one of `site`'s `pads`, that keeps off the
/// others, by the far side of the cradle if need be. A crewmate at work
/// fills its pad, and in a one-tile alley a body cannot pass one. The way
/// keeps to open ground, the rule the route itself was planned by. It is
/// sought first within the cradle's own width of its footprint, which
/// bounds the usual search, and then anywhere: walls running on past the
/// cradle can leave the only way round beyond that.
fn round_pads(
    state: &State,
    unit: &crate::Unit,
    site: &crate::Building,
    pads: &[TilePos],
    from: Vec2Fx,
    goal: TilePos,
) -> Option<Vec<TilePos>> {
    let (w, h) = site.kind.size();
    let reach = w.max(h);
    let (low, high) = (
        site.anchor.offset(-reach, -reach),
        site.anchor.offset(w - 1 + reach, h - 1 + reach),
    );
    let near =
        |tile: TilePos| (low.x..=high.x).contains(&tile.x) && (low.y..=high.y).contains(&tile.y);
    let open = |tile: TilePos| state.passable(tile) && (tile == goal || !pads.contains(&tile));
    let radius = unit.kind.stats().radius;
    let search = |within: &dyn Fn(TilePos) -> bool, cap: u32| {
        chassis::path::astar(
            state.map.width(),
            state.map.height(),
            TilePos::containing(from),
            goal,
            |tile| crate::geometry::hull_open(tile, radius, |t| within(t) && open(t)),
            cap,
        )
    };
    let area = u32::try_from((high.x - low.x + 1) * (high.y - low.y + 1)).unwrap_or(0);
    search(&near, area)
        .or_else(|| search(&|_| true, crate::stats::PATH_EXPANSION_CAP))
        .map(|waypoints| {
            crate::tick::movement::round_standing_hulls(state, unit, from, waypoints, open)
        })
}

/// Whether `kind` cuts with a drum across the front of a hull broader than
/// a small body, as the Maw does: it cuts a building only with the drum
/// pressed flat against one of its sides.
pub(in crate::tick) fn square_cutter(kind: crate::UnitKind) -> bool {
    kind.crushes()
}

/// Half the width of a wide cutter's drum, end plate to end plate, as the
/// Maw's art draws it.
const DRUM_HALF_WIDTH: Fx = Fx::lit("0.95");

/// How far ahead of the drum's edge a side counts as under it: the contact
/// reach, and a little slack for a hull that settles just short.
const DRUM_SLACK: Fx = Fx::lit("0.03");

/// The cosine of the largest angle between a drum and a side it presses
/// flat against: about eight degrees.
const FLAT: Fx = Fx::lit("0.99");

/// How near a hostile building's outline must come to a wide cutter's drum
/// to jam its guns.
const JAM_REACH: Fx = Fx::lit("0.4");

/// The edge of a wide cutter's drum, its hull at `pos` facing `forward`:
/// it runs across the hull's front, square to its heading, where the hull's
/// collision edge meets it.
pub(in crate::tick) fn drum_edge(
    kind: crate::UnitKind,
    pos: Vec2Fx,
    forward: Vec2Fx,
) -> (Vec2Fx, Vec2Fx) {
    let middle = pos + forward * kind.stats().radius;
    let across = Vec2Fx::new(-forward.y, forward.x) * DRUM_HALF_WIDTH;
    (middle - across, middle + across)
}

/// Where `unit`'s drum presses flat against a side of `b`, with that
/// side's outward normal. `None` for a unit that is not a wide cutter, or a
/// drum askew to every side it reaches.
pub(in crate::tick) fn drum_contact(
    state: &State,
    unit: &crate::Unit,
    b: &crate::Building,
) -> Option<(Vec2Fx, Vec2Fx)> {
    if !square_cutter(unit.kind) {
        return None;
    }
    let forward = chassis::compass::dir(unit.heading);
    let reach = unit.kind.stats().contact_reach? + DRUM_SLACK;
    state.contact_surface(b).flat_contact(
        drum_edge(unit.kind, unit.pos, forward),
        forward,
        reach,
        FLAT,
    )
}

/// Whether `unit`'s drum comes near enough `b`'s outline, at any angle, to
/// jam its guns.
pub(in crate::tick) fn jams(state: &State, unit: &crate::Unit, b: &crate::Building) -> bool {
    let span = drum_span(unit.kind);
    square_cutter(unit.kind) && unit.pos.dist_sq(b.closest_point_to(unit.pos)) <= span * span && {
        let (from, to) = drum_edge(unit.kind, unit.pos, chassis::compass::dir(unit.heading));
        state.contact_surface(b).meets(from, to, JAM_REACH)
    }
}

/// Whether a wide cutter of `player`'s cuts `b` when its drum presses on
/// it: any standing hostile building but a buried charge, which lies under
/// the drum, not in its path.
pub(in crate::tick) fn cuts(state: &State, player: crate::PlayerId, b: &crate::Building) -> bool {
    b.hp > 0 && !b.provisional() && !b.kind.is_stealthy() && state.hostile(player, b.player)
}

/// A bound on how far from a wide cutter's position its drum reaches a
/// footprint.
pub(in crate::tick) fn drum_span(kind: crate::UnitKind) -> Fx {
    kind.stats().radius + DRUM_HALF_WIDTH + Fx::ONE
}

/// How near a hostile building in a wide cutter's way must lie for it to
/// turn to cut that building first. One farther along is left until the
/// route, which may yet change, comes nearer.
const PLOUGH_REACH: Fx = Fx::lit("20");

/// A route for `unit` from `from` to `goal` over open ground, stepping
/// round a friendly Maw standing in the way where there is room beside it.
/// A wide cutter on the attack, hunting or attacking, that finds none plans
/// through the hostile buildings its owner sees, which its drum cuts out of
/// its way.
pub(in crate::tick) fn route(
    state: &State,
    unit: &crate::Unit,
    from: Vec2Fx,
    goal: TilePos,
) -> Option<Vec<TilePos>> {
    crate::tick::movement::route_round_hulls(state, unit, from, goal).or_else(|| {
        (square_cutter(unit.kind)
            && matches!(unit.order, Order::Hunt { .. } | Order::Attack { .. }))
        .then(|| plough_route(state, unit, TilePos::containing(from), goal, false))
        .flatten()
    })
}

/// A wide cutter's route over open ground and through the buildings it
/// ploughs. Like any route it keeps clear of buildings its owner does not
/// see, unless `unseen_open`, when ground out of its owner's sight counts
/// as open.
fn plough_route(
    state: &State,
    unit: &crate::Unit,
    from: TilePos,
    goal: TilePos,
    unseen_open: bool,
) -> Option<Vec<TilePos>> {
    let (width, height) = (state.map.width(), state.map.height());
    let cell = |tile: TilePos| {
        ((0..width).contains(&tile.x) && (0..height).contains(&tile.y))
            .then(|| as_index(tile.y) * as_index(width) + as_index(tile.x))
    };
    let mut ploughed = vec![false; cell_count(width, height)];
    for b in state
        .buildings()
        .iter()
        .filter(|b| ploughs(state, unit.player, b))
    {
        for i in b.tiles().filter_map(cell) {
            ploughed[i] = true;
        }
    }
    let open = |tile: TilePos| {
        state.passable(tile)
            || (state.map.terrain_passable(tile)
                && (cell(tile).is_some_and(|i| ploughed[i])
                    || (unseen_open && !state.can_see(unit.player, tile))))
    };
    let radius = unit.kind.stats().radius;
    chassis::path::astar(
        width,
        height,
        from,
        goal,
        |tile| crate::geometry::hull_open(tile, radius, open),
        crate::stats::PATH_EXPANSION_CAP,
    )
}

/// Whether a wide cutter of `player`'s ploughs through `b`: a building it
/// cuts that its owner sees.
pub(in crate::tick) fn ploughs(
    state: &State,
    player: crate::PlayerId,
    b: &crate::Building,
) -> bool {
    cuts(state, player, b)
        && b.tiles().any(|tile| state.can_see(player, tile))
        && state.building_apparent(player, b)
}

/// The building a wide cutter turns to cut first on its way to `goal`: of
/// the hostile buildings within [`PLOUGH_REACH`] that its route runs
/// through, those its hull would cover at the first step blocked by any,
/// the nearest. With `unseen_open`, when buildings out of its sight close
/// every such route, it plans across their ground as open.
pub(in crate::tick) fn plough_blocker(
    state: &State,
    unit: &crate::Unit,
    goal: TilePos,
    unseen_open: bool,
) -> Option<BuildingId> {
    let blockers: Vec<&crate::Building> = state
        .buildings()
        .iter()
        .filter(|b| {
            unit.pos.dist_sq(b.closest_point_to(unit.pos)) <= PLOUGH_REACH * PLOUGH_REACH
                && ploughs(state, unit.player, b)
        })
        .collect();
    if blockers.is_empty() {
        return None;
    }
    let radius = unit.kind.stats().radius;
    plough_route(state, unit, unit.tile(), goal, false)
        .or_else(|| {
            unseen_open
                .then(|| plough_route(state, unit, unit.tile(), goal, true))
                .flatten()
        })?
        .into_iter()
        .find_map(|step| {
            let hull: Vec<TilePos> = crate::geometry::body_tiles(step.center(), radius).collect();
            blockers
                .iter()
                .filter(|b| b.tiles().any(|tile| hull.contains(&tile)))
                .min_by_key(|b| nearest(unit, b, b.closest_point_to(unit.pos)))
                .map(|b| b.id)
        })
}

/// Whether a wide cutter on a hunt passes `b` by rather than setting out
/// to cut it: a wall, which it cuts only where it stands in its way.
pub(in crate::tick) fn passes(unit: &crate::Unit, b: &crate::Building) -> bool {
    square_cutter(unit.kind) && matches!(unit.order, Order::Hunt { .. }) && b.kind.is_wall()
}

/// Ranks `b`, met at `point`, among buildings a wide cutter might cut:
/// nearest first, then by side relative to its heading, so mirrored
/// cutters choose mirrored buildings.
pub(in crate::tick) fn nearest(
    unit: &crate::Unit,
    b: &crate::Building,
    point: Vec2Fx,
) -> (Fx, Fx, Fx, BuildingId) {
    let forward = chassis::compass::dir(unit.heading);
    let side = |at: Vec2Fx| forward.x * (at.y - unit.pos.y) - forward.y * (at.x - unit.pos.x);
    (unit.pos.dist_sq(point), side(point), side(b.center()), b.id)
}

pub(in crate::tick) fn clearance(unit: &crate::Unit) -> Fx {
    unit.kind.stats().contact_reach.map_or_else(
        || unit.kind.stats().radius + crate::stats::RULES.work_footprint_gap,
        |reach| unit.kind.stats().radius + reach - const { Fx::lit("0.05") },
    )
}

/// Whether `unit` can finish its approach to `b` at `position`.
pub(in crate::tick) fn admits(
    state: &State,
    unit: &crate::Unit,
    b: &crate::Building,
    position: &crowding::Position,
) -> bool {
    admissible(state, unit, b, position.goal, position.point)
}

/// Whether a contact position can be driven to straight from its goal
/// tile's center, the way the motor finishes every final approach.
fn admissible(
    state: &State,
    unit: &crate::Unit,
    building: &crate::Building,
    goal: TilePos,
    point: Vec2Fx,
) -> bool {
    if point.dist_sq(goal.center()) > const { Fx::lit("2.25") } {
        return false;
    }
    let outlines = cut_outlines(state, unit, point);
    state
        .ground_terrain()
        .with_contact(Some(state.work_surface(unit, building)))
        .with_outlines(&outlines)
        .contact_clear(goal.center(), point, collision_radius(unit))
}

/// The outlines of the hostile buildings near `at` that a wide cutter
/// would cut. Pressing on a building, it meets these at their drawn shape,
/// as it meets its target, where their whole tiles would hold its hull off
/// a building set in a wall. Every other body meets them at whole tiles.
pub(in crate::tick) fn cut_outlines(
    state: &State,
    unit: &crate::Unit,
    at: Vec2Fx,
) -> Vec<crate::building_contact::Surface> {
    if !square_cutter(unit.kind) {
        return Vec::new();
    }
    // A stance lies within 1.5 tiles of the goal tile its admissibility
    // sweep starts from, so this reaches every building the hull meets on
    // the way.
    let span = collision_radius(unit) + const { Fx::lit("2") };
    state
        .buildings()
        .iter()
        .filter(|b| {
            cuts(state, unit.player, b) && at.dist_sq(b.closest_point_to(at)) <= span * span
        })
        .map(|b| state.contact_surface(b))
        .collect()
}

pub(in crate::tick) fn collision_radius(unit: &crate::Unit) -> Fx {
    unit.kind
        .stats()
        .radius
        .min(clearance(unit) - const { Fx::lit("0.002") })
}

/// The surface bounding `unit`'s motion, if any. `drop_offs` are the
/// standing drop-offs of this moment.
pub(in crate::tick) fn surface_for(
    state: &State,
    drop_offs: &economy::DropOffs,
    unit: &crate::Unit,
) -> Option<crate::building_contact::Surface> {
    if unit.domain() != Domain::Ground {
        return None;
    }
    let target = match unit.order {
        Order::Attack { target, .. } if unit.kind.stats().contact_reach.is_some() => state
            .attack_view(unit.player, target)
            .and_then(|view| match view.entity {
                Some(Target::Building(id)) => Some(id),
                _ => None,
            }),
        Order::Build { site } => Some(site),
        Order::Repair { building }
        | Order::Salvage { building }
        | Order::Tend {
            weld: Some(Target::Building(building)),
            ..
        } => Some(building),
        Order::ReturnCargo { foundry, .. } => Some(foundry),
        Order::Harvest { withdrawing, .. } if unit.carrying() > 0 => {
            delivery_drop_off(state, drop_offs, unit, withdrawing)
        }
        _ => None,
    };
    let b = target
        .and_then(|id| state.building(id))
        .filter(|b| {
            // Within a tile and a half of the footprint, from a wide hull's edge.
            let near =
                const { Fx::lit("1.5") } + crate::stats::hull_excess(unit.kind.stats().radius);
            b.hp > 0 && unit.pos.dist_sq(b.closest_point_to(unit.pos)) <= near * near
        })
        .or_else(|| {
            (!state.passable(unit.tile()))
                .then(|| {
                    state
                        .buildings_at(unit.tile())
                        .find(|b| !b.kind.is_stealthy() && !b.provisional())
                })
                .flatten()
        })?;
    Some(state.work_surface(unit, b))
}

/// The drop-off whose surface bounds a loaded Harvest worker, if it is unloading,
/// routing to one, or stopping beside one.
fn delivery_drop_off(
    state: &State,
    drop_offs: &economy::DropOffs,
    unit: &crate::Unit,
    withdrawing: bool,
) -> Option<BuildingId> {
    if let Some(release) = unit.unloading() {
        return Some(release.foundry);
    }
    if let Some(path) = &unit.path {
        return drop_offs
            .of(state, unit.player)
            .find(|b| crate::tick::tile_adjacent_to_rect(path.goal, b.anchor, b.kind.size()))
            .map(|b| b.id);
    }
    // A delivery gives up its route on coming into reach, still rolling. A hull
    // that then coasts or is shoved onto the outline is out of reach, and can
    // only back off by turning away from the drop-off.
    let full = unit
        .kind
        .stats()
        .harvest
        .is_some_and(|h| unit.carrying() >= h.capacity);
    if withdrawing || full {
        economy::drop_off_in_reach(state, drop_offs, unit)
    } else {
        None
    }
}

/// A worker that already reaches the surface stops where it stands instead
/// of finishing the walk to its chosen position, so a position it cannot
/// land on never keeps it from working. A crew member stops only on the pad
/// it set out for: one passing over another pad on its way would leave its
/// own empty and crowd the crewmate bound for that one.
pub(super) fn approach_worker(
    state: &mut State,
    index: &UnitIndex,
    id: UnitId,
    building: BuildingId,
) -> bool {
    let unit = state.unit(id).expect("contact unit");
    let passing = unit
        .path
        .as_ref()
        .is_some_and(|path| path.goal != unit.tile())
        && state
            .building(building)
            .is_some_and(|b| state.crew_pads_for(unit, b).is_some());
    if !passing && state.in_building_work_reach(unit, building) {
        state.unit_mut(id).expect("contact unit").path = None;
        return true;
    }
    // With every place taken, pressing toward one only shoves the crew: a
    // worker that has reached the crew stands by until a place frees.
    if crew_full(state, index, id, building) && touches_crew(state, index, id) {
        state.unit_mut(id).expect("contact unit").path = None;
        return true;
    }
    approach(state, index, id, building)
}

/// Whether a body at its post holds every place from which worker `id`
/// could work `building` once it stands beside it. A crew's pads keep
/// their own cap, so they never count as full here.
pub(super) fn crew_full(
    state: &State,
    index: &UnitIndex,
    id: UnitId,
    building: BuildingId,
) -> bool {
    let (Some(unit), Some(b)) = (state.unit(id), state.building(building)) else {
        return false;
    };
    let (anchor, size) = (b.anchor, b.kind.size());
    let beside = unit
        .pos
        .dist_sq(crate::geometry::footprint_contact(unit.pos, anchor, size))
        <= const { Fx::lit("6.25") };
    if !beside || crew_pad_entries(state, unit, b).is_some() {
        return false;
    }
    let points: Vec<Vec2Fx> = stance_positions(state, unit, b, None)
        .into_iter()
        .filter(|position| admits(state, unit, b, position))
        .map(|position| position.point)
        .collect();
    let center = anchor.center()
        + Vec2Fx::new(Fx::from_num(size.0 - 1), Fx::from_num(size.1 - 1)) / Fx::from_num(2);
    crowding::all_held(state, index, (id, crowding::Post::Contact), center, &points)
}

/// Whether worker `id` touches a body on the same job that is at its post
/// or standing by: the end of the crew it would otherwise press into.
fn touches_crew(state: &State, index: &UnitIndex, id: UnitId) -> bool {
    let unit = state.unit(id).expect("contact unit");
    let window = index.contact_window();
    let tile = unit.tile();
    (tile.y - window..=tile.y + window).any(|y| {
        index
            .row_span(y, tile.x - window, tile.x + window)
            .iter()
            .any(|&(_, slot)| {
                let other = &state.units()[slot];
                other.id != id
                    && other.player == unit.player
                    && other.order == unit.order
                    && (other.path.is_none() || crowding::post(state, other).is_some())
                    && crate::tick::reach::touching(unit, other)
            })
    })
}
