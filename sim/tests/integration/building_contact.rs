//! Local building interaction preserves tile routing and permits a bounded final approach.
use crate::common::{CommandExt, building_id, orders, run_until};
use aftermine_sim::{Command, Event, PlayerCommand, PlayerId, Scenario, State, Target, UnitKind};
use chassis::{fx::Fx, grid::TilePos};
use serde_json::json;

fn scene(kind: &str, own_building: bool) -> State {
    let scenario: Scenario = serde_json::from_value(json!({
        "name":"local contact", "mode":"sandbox", "map":vec!["................................";24],
        "players":[{"name":"Local","scrap":10000,"bot":false},{"name":"Target","scrap":0,"bot":false}],
        "units":[{"player":0,"kind":kind,"x":12,"y":9}],
        "buildings":[{"player":i32::from(!own_building),"kind":"fabricator","x":10,"y":10}]
    })).unwrap();
    scenario.build().unwrap()
}
fn command(command: Command) -> PlayerCommand {
    PlayerCommand {
        player: PlayerId(0),
        command,
    }
}

#[test]
fn melee_reaches_the_inset_and_can_leave_it() {
    let mut state = scene("scuttler", false);
    let id = state.units()[0].id;
    let building = state.buildings()[0].id;
    let mut hit = false;
    for tick in 0..160 {
        let report = state.tick(&if tick == 0 {
            vec![command(orders::attack([id], Target::Building(building)))]
        } else {
            vec![]
        });
        if report
            .events
            .iter()
            .any(|e| matches!(e, Event::AttackHit { .. }))
        {
            let u = state.unit(id).unwrap();
            let b = state.building(building).unwrap();
            let reach = u.kind.stats().radius + u.kind.stats().contact_reach.unwrap();
            assert!(u.pos.dist_sq(state.contact_surface(b).closest(u.pos)) <= reach * reach);
            assert!(
                u.pos.y > Fx::from_num(10),
                "did not enter inset: {:?}",
                u.pos
            );
            let restored: State =
                serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
            assert_eq!(state.hash(), restored.hash());
            hit = true;
            break;
        }
    }
    assert!(hit, "never reached building");
    state.tick(&[command(orders::run([id], TilePos::new(11, 5)))]);
    for _ in 0..160 {
        state.tick(&[]);
        if state
            .unit(id)
            .unwrap()
            .pos
            .dist_sq(TilePos::new(11, 5).center())
            < Fx::ONE
        {
            break;
        }
    }
    assert!(
        state
            .unit(id)
            .unwrap()
            .pos
            .dist_sq(TilePos::new(11, 5).center())
            < Fx::ONE,
        "could not leave inset: {:?}",
        state.unit(id)
    );
}

#[test]
fn worker_repairs_at_the_surface_then_obeys_a_new_move() {
    for kind in [UnitKind::Harvester, UnitKind::Excavator] {
        let state = scene(
            if kind == UnitKind::Harvester {
                "harvester"
            } else {
                "excavator"
            },
            true,
        );
        let id = state.units()[0].id;
        let building = state.buildings()[0].id;
        // Sent away, the worker stays put rather than going back to weld.
        let state = crate::common::idle_welds_off(&state, &[id]);
        let mut data = serde_json::to_value(&state).unwrap();
        data["buildings"][0]["hp"] = json!(100);
        let mut state: State = serde_json::from_value(data).unwrap();
        state.tick(&[command(orders::repair([id], building))]);
        let mut repaired = false;
        for _ in 0..250 {
            state.tick(&[]);
            if state.building(building).unwrap().hp > 100 {
                repaired = true;
                break;
            }
        }
        assert!(repaired, "{kind:?} failed to repair: {:?}", state.unit(id));
        state.tick(&[command(orders::run([id], TilePos::new(16, 10)))]);
        for _ in 0..250 {
            state.tick(&[]);
        }
        assert!(
            state
                .unit(id)
                .unwrap()
                .pos
                .dist_sq(TilePos::new(16, 10).center())
                < Fx::ONE,
            "{kind:?} failed to leave: {:?}",
            state.unit(id)
        );
    }
}

#[test]
fn rectangular_building_wall_still_blocks_ordinary_travel() {
    let scenario:Scenario=serde_json::from_value(json!({
        "name":"sealed wall", "mode":"sandbox", "map":vec!["........................";16],
        "players":[{"name":"Local","scrap":0,"bot":false},{"name":"Target","scrap":0,"bot":false}],
        "units":[{"player":0,"kind":"harvester","x":7,"y":7}],
        "buildings":(0..16).step_by(2).map(|y|json!({"player":1,"kind":"fabricator","x":12,"y":y})).collect::<Vec<_>>()
    })).unwrap();
    let mut state = scenario.build().unwrap();
    let id = state.units()[0].id;
    state.tick(&[command(orders::run([id], TilePos::new(18, 7)))]);
    for _ in 0..350 {
        state.tick(&[]);
        assert!(state.unit(id).unwrap().pos.x < Fx::from_num(12));
    }
    for y in 0..16 {
        assert!(!state.passable(TilePos::new(12, y)));
    }
}

#[test]
fn unusable_building_stances_stall_once_and_obey_order_failure_policy() {
    for (kind, own_building) in [("harvester", true), ("sentinel", false)] {
        let mut map = vec![vec!['#'; 12]; 12];
        map[4][4] = '.';
        map[3][4] = '.';
        for row in &mut map[5..7] {
            row[5..7].fill('.');
        }
        let scenario: Scenario = serde_json::from_value(json!({
            "name":"unusable stance", "mode":"sandbox", "map":map.into_iter().map(|row| row.into_iter().collect::<String>()).collect::<Vec<_>>(),
            "players":[{"name":"Local","scrap":10000,"bot":false},
                       {"name":"Target","scrap":0,"bot":false}],
            "units":[{"player":0,"kind":kind,"x":4,"y":4}],
            "buildings":[{"player":i32::from(!own_building),"kind":"foundry","x":5,"y":5}]
        })).unwrap();
        let initial = scenario.build().unwrap();
        let id = initial.units()[0].id;
        let building = initial.buildings()[0].id;
        let mut data = serde_json::to_value(initial).unwrap();
        data["buildings"][0]["hp"] = json!(100);
        let mut state: State = serde_json::from_value(data).unwrap();
        let order = if own_building {
            orders::repair([id], building)
        } else {
            orders::attack([id], Target::Building(building))
        };
        let mut events = state
            .tick(&[
                command(order),
                command(orders::run([id], TilePos::new(4, 3)).queued()),
            ])
            .events;
        for _ in 0..10 {
            events.extend(state.tick(&[]).events);
        }
        assert_eq!(events.iter().filter(|event| matches!(event,
            Event::OrderStalled { unit, reason: aftermine_sim::event::StallReason::NoRoute, .. } if *unit == id
        )).count(), 1, "{kind}: {events:?}");
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::CommandRejected { .. })),
            "{kind}: {events:?}"
        );
        let unit = state.unit(id).unwrap();
        assert!(unit.queue.is_empty(), "{kind}: {unit:?}");
        if own_building {
            assert!(
                matches!(unit.order, aftermine_sim::Order::Run { goal } if goal.tile() == TilePos::new(4, 3)),
                "{kind}: {unit:?}"
            );
        } else {
            assert!(
                matches!(unit.order, aftermine_sim::Order::Idle),
                "{kind}: {unit:?}"
            );
        }
        assert!(
            !matches!(
                unit.order,
                aftermine_sim::Order::Repair { .. } | aftermine_sim::Order::Attack { .. }
            ),
            "{kind}: {unit:?}"
        );
    }
}

#[test]
fn builders_reach_a_stance_past_a_neighboring_footprint_corner() {
    for x in [19, 21] {
        let scenario: Scenario = serde_json::from_value(json!({
            "name":"neighbor corner", "mode":"sandbox", "map":vec!["................................";24],
            "players":[{"name":"Local","scrap":10000,"bot":false}],
            "units":[{"player":0,"kind":"harvester","x":x,"y":12}],
            "buildings":[{"player":0,"kind":"flak_turret","x":20,"y":15}]
        }))
        .unwrap();
        let mut state = scenario.build().unwrap();
        let id = state.units()[0].id;
        state.tick(&[command(orders::build(
            [id],
            aftermine_sim::BuildingKind::Turret,
            TilePos::new(20, 16),
        ))]);
        let site = building_id(&state, |b| b.anchor == TilePos::new(20, 16));
        let mut started = false;
        for _ in 0..300 {
            state.tick(&[]);
            if state
                .building(site)
                .unwrap()
                .construction_progress()
                .unwrap_or(0)
                > 0
            {
                started = true;
                break;
            }
        }
        assert!(started, "builder from x={x} froze: {:?}", state.unit(id));
        assert!(state.in_building_work_reach(state.unit(id).unwrap(), site));
    }
}

/// A paid, revealed site at `anchor` beside `buildings`, ordered from a
/// harvester parked a few tiles below it. A distant Fabricator unlocks
/// every kind.
fn paid_site(
    kind: aftermine_sim::BuildingKind,
    anchor: TilePos,
    buildings: serde_json::Value,
) -> (State, aftermine_sim::UnitId, aftermine_sim::BuildingId) {
    let map = vec!["................................".to_string(); 24];
    order_site(
        site_scene(&map, anchor.offset(0, 4), buildings),
        kind,
        anchor,
    )
}

/// A sandbox on `map` with a Harvester on `start` beside `buildings` and a
/// distant Fabricator.
fn site_scene(map: &[String], start: TilePos, mut buildings: serde_json::Value) -> State {
    buildings
        .as_array_mut()
        .unwrap()
        .push(json!({"player":0,"kind":"fabricator","x":28,"y":20}));
    let scenario: Scenario = serde_json::from_value(json!({
        "name":"paid site", "mode":"sandbox", "map":map,
        "players":[{"name":"Local","scrap":10000,"bot":false}],
        "units":[{"player":0,"kind":"harvester","x":start.x,"y":start.y}],
        "buildings": buildings,
    }))
    .unwrap();
    scenario.build().unwrap()
}

/// `state` once its first unit is ordered to build a `kind` at `anchor`.
fn order_site(
    mut state: State,
    kind: aftermine_sim::BuildingKind,
    anchor: TilePos,
) -> (State, aftermine_sim::UnitId, aftermine_sim::BuildingId) {
    let id = state.units()[0].id;
    let report = state.tick(&[command(orders::build([id], kind, anchor))]);
    let site = state
        .buildings()
        .iter()
        .find(|b| b.anchor == anchor && !b.built())
        .unwrap_or_else(|| panic!("{:?}", report.events))
        .id;
    assert!(!state.building(site).unwrap().provisional());
    (state, id, site)
}

/// `state` with `id` at rest at `pos`, walking `waypoints` toward `point`.
fn walking(
    state: &State,
    id: aftermine_sim::UnitId,
    pos: chassis::fx::Vec2Fx,
    waypoints: Vec<TilePos>,
    point: Option<chassis::fx::Vec2Fx>,
) -> State {
    let mut data = serde_json::to_value(state).unwrap();
    let unit = data["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|unit| unit["id"] == json!(id))
        .unwrap();
    unit["pos"] = json!(pos);
    unit["motor"]["speed"] = json!(Fx::ZERO);
    unit["path"] = json!(aftermine_sim::state::PathFollow {
        final_point: point,
        goal: *waypoints.last().unwrap(),
        waypoints,
        next: 0,
        clearing: false,
    });
    serde_json::from_value(data).unwrap()
}

/// The tile beside a footprint in direction `(dx, dy)`: a face's first
/// tile, or the diagonal tile off a corner.
fn beside(anchor: TilePos, size: (i32, i32), (dx, dy): (i32, i32)) -> TilePos {
    let along = |d: i32, start: i32, span: i32| match d {
        -1 => start - 1,
        0 => start,
        _ => start + span,
    };
    TilePos::new(along(dx, anchor.x, size.0), along(dy, anchor.y, size.1))
}

/// The footprint's ring of neighboring tiles, clockwise from its top-left
/// corner, so consecutive tiles are cardinal steps.
fn ring(anchor: TilePos, size: (i32, i32)) -> Vec<TilePos> {
    let (left, top) = (anchor.x - 1, anchor.y - 1);
    let (right, bottom) = (anchor.x + size.0, anchor.y + size.1);
    let mut tiles: Vec<_> = (left..right).map(|x| TilePos::new(x, top)).collect();
    tiles.extend((top..bottom).map(|y| TilePos::new(right, y)));
    tiles.extend((left + 1..=right).rev().map(|x| TilePos::new(x, bottom)));
    tiles.extend((top + 1..=bottom).rev().map(|y| TilePos::new(left, y)));
    tiles
}

/// A builder within reach of the surface works where it stands, whatever
/// position its route was taking it to: around a solid footprint, or
/// through a Scuttle Charge's own open tile into its outline.
#[test]
fn a_builder_in_reach_works_where_it_stands_from_every_side_and_corner() {
    use aftermine_sim::BuildingKind;
    let around = [
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
    ];
    for kind in [
        BuildingKind::ScuttleCharge,
        BuildingKind::Turret,
        BuildingKind::Fabricator,
    ] {
        let anchor = TilePos::new(14, 10);
        let size = kind.size();
        let (state, id, site) = paid_site(kind, anchor, json!([]));
        let clearance =
            UnitKind::Harvester.stats().radius + aftermine_sim::stats::RULES.work_footprint_gap;
        let surface = state.work_surface(state.unit(id).unwrap(), state.building(site).unwrap());
        for side in around {
            let from = beside(anchor, size, side);
            let to = beside(anchor, size, (-side.0, -side.1));
            let pos = surface.stance(from.center(), clearance);
            let waypoints = if kind == BuildingKind::ScuttleCharge {
                vec![anchor, to]
            } else {
                let ring = ring(anchor, size);
                let start = ring.iter().position(|&t| t == from).unwrap();
                let end = ring.iter().position(|&t| t == to).unwrap();
                (1..=(end + ring.len() - start) % ring.len())
                    .map(|step| ring[(start + step) % ring.len()])
                    .collect()
            };
            let mut state = walking(
                &state,
                id,
                pos,
                waypoints,
                Some(surface.stance(to.center(), clearance)),
            );
            assert!(state.in_building_work_reach(state.unit(id).unwrap(), site));
            for _ in 0..3 {
                state.tick(&[]);
            }
            let unit = state.unit(id).unwrap();
            assert!(
                state
                    .building(site)
                    .unwrap()
                    .construction_progress()
                    .unwrap_or(0)
                    > 0,
                "{kind:?} from {side:?} never started: {unit:?}"
            );
            assert!(state.in_building_work_reach(unit, site));
        }
    }
}

/// A position chosen before a neighboring site took the ground beside it
/// can no longer be landed on. The builder chooses again rather than
/// shuttling between its goal tile's center and the contact band.
#[test]
fn a_builder_chooses_again_when_new_ground_spoils_its_position() {
    let anchor = TilePos::new(12, 10);
    let (state, id, site) = paid_site(
        aftermine_sim::BuildingKind::Reclaimer,
        anchor,
        json!([{"player":0,"kind":"barricade","x":13,"y":10}]),
    );
    let goal = TilePos::new(12, 11);
    let spoiled = state.contact_surface(state.building(site).unwrap()).stance(
        chassis::fx::Vec2Fx::new(Fx::lit("12.98"), Fx::lit("11.33")),
        UnitKind::Harvester.stats().radius + aftermine_sim::stats::RULES.work_footprint_gap,
    );
    let mut state = walking(&state, id, goal.center(), vec![goal], Some(spoiled));
    let mut started = false;
    for _ in 0..100 {
        state.tick(&[]);
        if state
            .building(site)
            .unwrap()
            .construction_progress()
            .unwrap_or(0)
            > 0
        {
            started = true;
            break;
        }
    }
    assert!(started, "builder never started: {:?}", state.unit(id));
}

/// A worker docked on a Foundry's shoulder holds a route whose first leg
/// would graze the Foundry's outline. It backs out of the contact band and
/// walks on instead of standing refused forever.
#[test]
fn a_docked_worker_backs_off_a_footprint_its_first_leg_would_graze() {
    let (state, id, _) = paid_site(
        aftermine_sim::BuildingKind::Turret,
        TilePos::new(20, 12),
        json!([{"player":0,"kind":"foundry","x":8,"y":7}]),
    );
    let goal = TilePos::new(10, 9);
    let mut state = walking(
        &state,
        id,
        chassis::fx::Vec2Fx::new(Fx::lit("9.6893"), Fx::lit("7.0726")),
        vec![TilePos::new(10, 7), TilePos::new(10, 8), goal],
        None,
    );
    let mut data = serde_json::to_value(&state).unwrap();
    data["units"][0]["order"] = json!(aftermine_sim::Order::Run { goal: goal.into() });
    state = serde_json::from_value(data).unwrap();
    let mut arrived = false;
    for _ in 0..100 {
        state.tick(&[]);
        if state.unit(id).unwrap().tile() == goal {
            arrived = true;
            break;
        }
    }
    assert!(arrived, "worker never left the dock: {:?}", state.unit(id));
}

/// A site's outline follows its scaffold, then the raised frame, then the
/// finished building, and a later outline can reach past the one before.
/// From whichever side it arrives, a builder docks clear of every outline
/// the site will show: once its first weld lands it welds every tick to
/// completion and never sets out again, and the finished building stands
/// clear of its hull.
#[test]
fn a_builder_raises_a_site_through_every_outline_it_shows() {
    use aftermine_sim::BuildingKind;
    let (anchor, bore) = (TilePos::new(14, 10), TilePos::new(2, 2));
    let mut map = vec!["................................".to_string(); 24];
    for frame in [anchor, bore] {
        let column = usize::try_from(frame.x).unwrap();
        map[usize::try_from(frame.y).unwrap()].replace_range(column..=column, "E");
    }
    // A Deep Bore and a Crucible unlock the kinds the Fabricator does not.
    let tech = json!([
        {"player":0,"kind":"extractor","x":bore.x,"y":bore.y},
        {"player":0,"kind":"crucible","x":24,"y":2},
    ]);
    for kind in BuildingKind::ALL {
        if kind.crew_pads().is_some() {
            continue;
        }
        let (w, h) = kind.size();
        let mut map = map.clone();
        if kind != BuildingKind::Extractor {
            let column = usize::try_from(anchor.x).unwrap();
            map[usize::try_from(anchor.y).unwrap()].replace_range(column..=column, ".");
        }
        for start in [
            anchor.offset(0, -4),
            anchor.offset(w + 3, 0),
            anchor.offset(0, h + 3),
            anchor.offset(-4, 0),
        ] {
            let mut scene = serde_json::to_value(site_scene(&map, start, tech.clone())).unwrap();
            for b in scene["buildings"].as_array_mut().unwrap() {
                if b["kind"] == json!("extractor") {
                    b["tier"] = json!(1);
                }
            }
            let (mut state, id, site) =
                order_site(serde_json::from_value(scene).unwrap(), kind, anchor);
            let mut stages = vec![];
            let mut welding = false;
            for _ in 0..2000 {
                let before = state
                    .building(site)
                    .unwrap()
                    .construction_progress()
                    .unwrap();
                state.tick(&[]);
                let b = state.building(site).unwrap();
                if b.built() {
                    break;
                }
                let progress = b.construction_progress().unwrap();
                if welding {
                    let unit = state.unit(id).unwrap();
                    assert!(
                        progress > before && unit.path.is_none(),
                        "{kind:?} from {start:?} stopped welding at stage {:?}: {unit:?}",
                        b.construction_stage()
                    );
                }
                welding = progress > 0;
                if stages.last() != Some(&b.construction_stage()) {
                    stages.push(b.construction_stage());
                }
            }
            let b = state.building(site).unwrap();
            assert!(b.built(), "{kind:?} from {start:?} never built");
            assert_eq!(stages.first(), Some(&Some(0)), "{kind:?} from {start:?}");
            let unit = state.unit(id).unwrap();
            let radius = unit.kind.stats().radius;
            assert!(
                unit.pos.dist_sq(state.contact_surface(b).closest(unit.pos)) >= radius * radius,
                "{kind:?} from {start:?} finished on its builder: {unit:?}"
            );
        }
    }
}

/// A building that begins an upgrade is redrawn as a scaffold, which can
/// reach past the face its welder pressed against. The welder's job ends
/// and it can still drive off.
#[test]
fn a_welder_whose_building_begins_an_upgrade_stands_down_and_can_leave() {
    let scenario: Scenario = serde_json::from_value(json!({
        "name":"upgrade under a welder", "mode":"sandbox", "map":vec!["................................";24],
        "players":[{"name":"Local","scrap":10000,"bot":false}],
        "units":[{"player":0,"kind":"harvester","x":12,"y":9}],
        "buildings":[
            {"player":0,"kind":"turret","x":11,"y":10},
            {"player":0,"kind":"fabricator","x":28,"y":20},
        ]
    }))
    .unwrap();
    let state = scenario.build().unwrap();
    let id = state.units()[0].id;
    let building = state.buildings()[0].id;
    let mut data = serde_json::to_value(&state).unwrap();
    data["buildings"][0]["hp"] = json!(100);
    let mut state: State = serde_json::from_value(data).unwrap();
    state.tick(&[command(orders::repair([id], building))]);
    for _ in 0..250 {
        state.tick(&[]);
        if state.building(building).unwrap().hp > 100 {
            break;
        }
    }
    let welder = state.unit(id).unwrap();
    assert!(state.in_building_work_reach(welder, building), "{welder:?}");
    let built = state.contact_surface(state.building(building).unwrap());
    assert!(welder.pos.dist(built.closest(welder.pos)) >= welder.kind.stats().radius);
    let report = state.tick(&[command(Command::UpgradeBuilding { building })]);
    assert!(
        state.building(building).unwrap().upgrading(),
        "{:?}",
        report.events
    );
    let scaffold = state.contact_surface(state.building(building).unwrap());
    let welder = state.unit(id).unwrap();
    assert!(
        welder.pos.dist(scaffold.closest(welder.pos)) < welder.kind.stats().radius,
        "the scaffold reaches into the welder: {welder:?}"
    );
    state.tick(&[]);
    assert!(
        !matches!(
            state.unit(id).unwrap().order,
            aftermine_sim::Order::Repair { .. }
        ),
        "{:?}",
        state.unit(id)
    );
    let goal = TilePos::new(16, 6);
    state.tick(&[command(orders::run([id], goal))]);
    for _ in 0..250 {
        state.tick(&[]);
    }
    assert!(
        state.unit(id).unwrap().pos.dist_sq(goal.center()) < Fx::ONE,
        "failed to leave: {:?}",
        state.unit(id)
    );
}

/// Six Harvesters at the foot of a sandbox, an Airworks site in its
/// top-left corner boxed in by a Fabricator to the east and a Crucible one
/// row below: its only work places lie in that row.
fn boxed_site(
    extra: Option<TilePos>,
) -> (
    State,
    Vec<aftermine_sim::UnitId>,
    Vec<aftermine_sim::BuildingId>,
) {
    let map = vec!["........................".to_string(); 16];
    let scenario: Scenario = serde_json::from_value(json!({
        "name":"boxed site", "mode":"sandbox", "map":map,
        "players":[{"name":"Local","scrap":10000,"bot":false}],
        "units": (0..6)
            .map(|i| json!({"player":0,"kind":"harvester","x":4 + i,"y":10}))
            .collect::<Vec<_>>(),
        "buildings":[
            {"player":0,"kind":"fabricator","x":2,"y":0},
            {"player":0,"kind":"crucible","x":0,"y":3},
            {"player":0,"kind":"fabricator","x":20,"y":12},
        ],
    }))
    .unwrap();
    let mut state = scenario.build().unwrap();
    let ids: Vec<_> = state.units().iter().map(|u| u.id).collect();
    let airworks = aftermine_sim::BuildingKind::Airworks;
    let mut commands = vec![command(orders::build(
        ids.clone(),
        airworks,
        TilePos::new(0, 0),
    ))];
    if let Some(anchor) = extra {
        commands.push(command(
            orders::build(ids.clone(), airworks, anchor).queued(),
        ));
    }
    state.tick(&commands);
    let mut sites: Vec<_> = state
        .buildings()
        .iter()
        .filter(|b| !b.built())
        .map(|b| (b.anchor != TilePos::new(0, 0), b.id))
        .collect();
    sites.sort_unstable();
    (state, ids, sites.into_iter().map(|(_, id)| id).collect())
}

#[test]
fn surplus_builders_at_a_boxed_in_site_stand_by() {
    let (mut state, ids, sites) = boxed_site(None);
    let site = sites[0];
    for _ in 0..100 {
        state.tick(&[]);
    }
    for _ in 0..60 {
        let before: Vec<_> = ids.iter().map(|id| state.unit(*id).unwrap().pos).collect();
        state.tick(&[]);
        assert!(
            !state.building(site).unwrap().built(),
            "premise: still building"
        );
        for (id, was) in ids.iter().zip(before) {
            let unit = state.unit(*id).unwrap();
            assert_eq!(unit.order, aftermine_sim::Order::Build { site });
            if !state.in_building_work_reach(unit, site) {
                assert!(
                    (unit.pos - was).length() < Fx::lit("0.01"),
                    "a builder with no place to work moved from {was:?} to {:?}",
                    unit.pos
                );
            }
        }
    }
}

#[test]
fn surplus_builders_move_on_to_their_next_queued_site() {
    let (mut state, ids, sites) = boxed_site(Some(TilePos::new(10, 6)));
    let (boxed, next) = (sites[0], sites[1]);
    let on = |state: &State, site| {
        ids.iter()
            .filter(|id| state.unit(**id).unwrap().order == aftermine_sim::Order::Build { site })
            .count()
    };
    run_until(&mut state, 300, |state, _| on(state, next) > 0);
    assert!(on(&state, next) > 0, "no builder moved on");
    assert!(
        !state.building(boxed).unwrap().built(),
        "nobody moved on until the boxed site was built"
    );
    let crew = ids
        .iter()
        .filter(|id| state.unit(**id).unwrap().order == aftermine_sim::Order::Build { site: boxed })
        .count();
    assert!((1..6).contains(&crew), "{crew} stayed on the boxed site");
}

#[test]
fn a_builder_standing_by_takes_a_place_that_frees() {
    let (mut state, ids, sites) = boxed_site(None);
    let site = sites[0];
    for _ in 0..100 {
        state.tick(&[]);
    }
    let working = |state: &State| -> Vec<_> {
        ids.iter()
            .copied()
            .filter(|id| state.in_building_work_reach(state.unit(*id).unwrap(), site))
            .collect()
    };
    let crew = working(&state);
    assert!(crew.len() < ids.len(), "premise: some stand by");
    let leaver = crew[0];
    state.tick(&[command(orders::run([leaver], TilePos::new(12, 12)))]);
    run_until(&mut state, 60, |state, _| {
        working(state).iter().any(|id| !crew.contains(id))
    });
    assert!(
        working(&state).iter().any(|id| !crew.contains(id)),
        "nobody stepped into the freed place"
    );
}
