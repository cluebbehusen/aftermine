use super::*;
use crate::frame::gap;

/// Ticks after which an unseen point is worth a scout.
const STALE: u64 = crate::missions::STALE_TICKS;

/// The field with a West Surveyor, at tick `tick`.
fn scouting(tick: u64) -> (Scenario, State) {
    let mut scenario = field();
    scenario.units.push(unit(0, UnitKind::Surveyor, 6, 9));
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, tick, &[]);
    (scenario, state)
}

/// Where each ground scout was sent to look.
fn looks(commands: &[PlayerCommand]) -> Vec<(Vec<UnitId>, TilePos)> {
    commands_of(commands, |command| match command {
        Command::Scout { units, goal, .. } => Some((units.clone(), *goal)),
        _ => None,
    })
}

fn scouts(missions: &[MissionStatus]) -> Vec<MissionStatus> {
    missions
        .iter()
        .copied()
        .filter(|mission| matches!(mission.kind, MissionKind::Scout { .. }))
        .collect()
}

#[test]
fn a_stale_hostile_start_draws_the_scout() {
    let (scenario, state) = scouting(STALE);
    let surveyor = at(&state, 6, 9);
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let [mission] = scouts(&trace.unwrap().missions)[..] else {
        panic!("one scout");
    };
    assert_eq!(mission.kind, MissionKind::Scout { point: 0 });
    assert_eq!(looks(&commands), [(vec![surveyor], mission.goal)]);
    let (width, height) = BuildingKind::Foundry.size();
    assert!(
        (43..43 + width).contains(&mission.goal.x) && (11..11 + height).contains(&mission.goal.y),
        "the scout looks at the East start itself: {:?}",
        mission.goal
    );
}

/// Three starts: West at (3, 2) and two seats far to the east, out of its
/// sight.
const FAR_PAIR: [&str; 16] = [
    "########################################",
    "#......................................#",
    "#..1...............................2...#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#......................................#",
    "#..................................3...#",
    "#......................................#",
    "########################################",
];

/// Three seats without teams on `FAR_PAIR` at tick `STALE`, West holding
/// `scrap` and `units`: two stale hostile starts.
fn stale_trio(units: Vec<UnitSpec>, scrap: u32) -> (Scenario, State) {
    let mut scenario = super::teams::trio([None; 3]);
    scenario.map = FAR_PAIR.map(str::to_owned).to_vec();
    scenario.units = units;
    scenario.players[0].scrap = scrap;
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    (scenario, state)
}

#[test]
fn each_stale_start_draws_its_own_scout() {
    let kestrel = UnitKind::Kestrel;
    let (scenario, state) = stale_trio(vec![unit(0, kestrel, 8, 9), unit(0, kestrel, 9, 9)], 0);
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let missions = scouts(&trace.unwrap().missions);
    let [first, second] = missions[..] else {
        panic!("a scout for each start: {missions:?}");
    };
    assert_ne!(first.kind, second.kind, "two distinct points");
    let sent = runs(&commands);
    for mission in [first, second] {
        assert!(
            sent.iter()
                .any(|(units, goal)| units.len() == 1 && *goal == mission.goal),
            "{sent:?}"
        );
    }
}

fn surveyors(commands: &[PlayerCommand]) -> usize {
    trains(commands)
        .into_iter()
        .filter(|(_, kind)| *kind == UnitKind::Surveyor)
        .count()
}

#[test]
fn a_scout_out_or_queued_takes_a_second_stale_start_it_reaches_in_time() {
    let (scenario, state) = stale_trio(vec![unit(0, UnitKind::Surveyor, 8, 9)], 1_000);
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let missions = scouts(&trace.unwrap().missions);
    assert_eq!(missions.len(), 1, "premise: one start held: {missions:?}");
    assert_eq!(
        surveyors(&commands),
        0,
        "the scout out sees the other start next: {commands:?}"
    );

    let (scenario, mut state) = stale_trio(Vec::new(), 1_000);
    let mut opponent = seat(&scenario, 0);
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert_eq!(surveyors(&commands), 1, "premise: no scout yet");
    state.tick(&commands);
    let interval = crate::decision_interval(BotDifficulty::Standard);
    advance_to(&mut state, STALE + interval, &[]);
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert_eq!(
        surveyors(&commands),
        0,
        "the queued scout will see both starts: {commands:?}"
    );
}

#[test]
fn a_seen_point_waits_until_stale() {
    // A seat that knows an armed enemy unit looks again once a point is
    // stale; one that knows none looks again once what it saw there is
    // forgotten, since the army it has not seen may be forming there.
    let (scenario, state) = scouting(3_600);
    let staged = |seen: u64, armed: bool| {
        let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
            json["memory"]["scouted"] = scouted(&scenario, seen);
            if armed {
                json["memory"]["units"] =
                    remembered([(900, UnitKind::Lancer, TilePos::new(40, 20), 3_600 - 12)]);
                json["memory"]["census"] = counted(&json["memory"]["units"]);
            }
        });
        looks(&opponent.act(&state, &mut OwnEvents::default()))
    };
    assert!(
        staged(3_600 - STALE + 12, true).is_empty(),
        "seen too recently"
    );
    assert_eq!(staged(3_600 - STALE, true).len(), 1, "stale again");
    let forgotten = crate::memory::UNIT_TICKS;
    assert!(
        staged(3_600 - forgotten + 12, false).is_empty(),
        "no army known, but seen too recently"
    );
    assert_eq!(
        staged(3_600 - forgotten, false).len(),
        1,
        "no army known: a look again once what was seen is forgotten"
    );
}

#[test]
fn a_seat_that_knows_no_enemy_army_trains_no_scout_sooner() {
    // A standing scout looks again sooner while the seat knows no armed enemy
    // unit, but a new one is trained only for a point unseen the full time.
    let mut scenario = field();
    scenario.players[0].scrap = 1_000;
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 3_600, &[]);
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["memory"]["scouted"] = scouted(&scenario, 3_600 - STALE + 12);
    });
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert!(
        trains(&commands)
            .iter()
            .all(|(_, kind)| *kind != UnitKind::Surveyor),
        "{commands:?}"
    );
}

#[test]
fn a_seat_without_scouts_trains_one() {
    let mut scenario = field();
    scenario.players[0].scrap = 1_000;
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let foundry = foundries(&state, PlayerId(0))[0];
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    // The scout queues behind the Harvester the worker step gave the only
    // Foundry rather than wait for it to stand idle.
    assert_eq!(
        trains(&commands),
        [
            (foundry, UnitKind::Harvester),
            (foundry, UnitKind::Surveyor)
        ],
        "{commands:?}"
    );

    scenario.buildings.extend([
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Fabricator,
            x: 6,
            y: 16,
        },
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Airworks,
            x: 10,
            y: 16,
        },
    ]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let airworks = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::Airworks)
        .unwrap()
        .id;
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let trained = trains(&commands);
    assert!(
        trained.contains(&(airworks, UnitKind::Kestrel)),
        "{trained:?}"
    );
    assert!(!trained.iter().any(|(_, kind)| *kind == UnitKind::Surveyor));
}

#[test]
fn mirrored_seats_scout_alike() {
    let mut scenario = field();
    scenario.units.extend([
        unit(0, UnitKind::Surveyor, 6, 9),
        unit(1, UnitKind::Surveyor, 41, 14),
    ]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let west = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let east = seat(&scenario, 1).act(&state, &mut OwnEvents::default());
    assert_eq!(looks(&west).len(), 1);
    assert_eq!(mirror(&state, west), east);
}

/// The arena with two West Sentinels at `defenders` and two East Sentinels
/// raiding beside them, the first raider down to `hp`.
fn skirmish(defenders: [(i32, i32); 2], hp: u32) -> (Scenario, State, UnitId) {
    let mut scenario = arena(0);
    for (x, y) in defenders {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    scenario.units.extend([
        unit(1, UnitKind::Sentinel, 10, 5),
        unit(1, UnitKind::Sentinel, 10, 6),
    ]);
    let state = scenario.build().unwrap();
    let weakest = at(&state, 10, 5);
    let state = wounded(&state, weakest, hp);
    (scenario, state, weakest)
}

fn veteran() -> BotConfig {
    rung(BotDifficulty::Veteran)
}

fn scrapheap() -> BotConfig {
    rung(BotDifficulty::Scrapheap)
}

#[test]
fn veteran_focuses_the_weakest_enemy_with_the_members_that_reach_it() {
    let (scenario, state, weakest) = skirmish([(8, 5), (8, 6)], 20);
    let mut members = vec![at(&state, 8, 5), at(&state, 8, 6)];
    members.sort_unstable();
    let commands = seat_with(&scenario, 0, veteran()).act(&state, &mut OwnEvents::default());
    assert_eq!(
        attacks(&commands),
        [(members.clone(), AttackTarget::Unit(weakest))]
    );
    let standard = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert_eq!(
        attacks(&standard),
        [(members, AttackTarget::Unit(weakest))],
        "a wound this deep shows on Standard's health bars too"
    );

    // One member out of reach keeps its own order; the one that reaches
    // focuses without waiting for it.
    let (scenario, state, weakest) = skirmish([(5, 8), (8, 5)], 20);
    let commands = seat_with(&scenario, 0, veteran()).act(&state, &mut OwnEvents::default());
    assert!(!hunts(&commands).is_empty(), "premise: both defend");
    assert_eq!(
        attacks(&commands),
        [(vec![at(&state, 8, 5)], AttackTarget::Unit(weakest))]
    );
}

/// Two West Sentinels beside the Foundry and two East raiders beside them:
/// a Warden down to `warden` health at (10, 5) and a Sentinel down to
/// `sentinel` at (10, 6), with each raider's id.
fn wounded_raiders(warden: u32, sentinel: u32) -> (Scenario, State, [UnitId; 2]) {
    let mut scenario = arena(0);
    scenario.units.extend([
        unit(0, UnitKind::Sentinel, 8, 5),
        unit(0, UnitKind::Sentinel, 8, 6),
        unit(1, UnitKind::Warden, 10, 5),
        unit(1, UnitKind::Sentinel, 10, 6),
    ]);
    let state = scenario.build().unwrap();
    let raiders = [at(&state, 10, 5), at(&state, 10, 6)];
    let state = wounded(&state, raiders[0], warden);
    let state = wounded(&state, raiders[1], sentinel);
    (scenario, state, raiders)
}

/// The enemy `config`'s first decision focuses.
fn focused(scenario: &Scenario, state: &State, config: BotConfig) -> AttackTarget {
    let commands = seat_with(scenario, 0, config).act(state, &mut OwnEvents::default());
    let [(_, target)] = attacks(&commands)[..] else {
        panic!("{commands:?}");
    };
    target
}

#[test]
fn standard_focuses_by_health_bar_quarters() {
    // The Warden shows under half a bar at three tenths of its health; the
    // Sentinel shows two thirds at 40 of 60, though it is nearer to dying.
    let three_tenths = UnitKind::Warden.stats().max_hp * 3 / 10;
    let (scenario, state, [warden, sentinel]) = wounded_raiders(three_tenths, 40);
    assert_eq!(
        focused(&scenario, &state, veteran()),
        AttackTarget::Unit(sentinel)
    );
    assert_eq!(
        focused(&scenario, &state, rung(BotDifficulty::Standard)),
        AttackTarget::Unit(warden)
    );
}

#[test]
fn scrapheap_focuses_the_nearest_threat_whatever_its_wounds() {
    let near = |hp: [u32; 2]| {
        let (scenario, state, raiders) = wounded_raiders(hp[0], hp[1]);
        let target = focused(&scenario, &state, scrapheap());
        assert!(raiders.iter().any(|id| target == AttackTarget::Unit(*id)));
        target
    };
    let whole = UnitKind::Warden.stats().max_hp;
    assert_eq!(near([20, 60]), near([whole, 5]), "wounds do not move it");
    let (scenario, state, [warden, _]) = wounded_raiders(20, 60);
    assert_eq!(
        focused(&scenario, &state, veteran()),
        AttackTarget::Unit(warden)
    );
}

#[test]
fn a_focus_is_not_reissued_while_it_holds() {
    let (scenario, mut state, weakest) = skirmish([(8, 5), (8, 6)], 55);
    let mut opponent = seat_with(&scenario, 0, veteran());
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert_eq!(attacks(&commands).len(), 1);
    advance_to(&mut state, 12, &commands);
    assert!(
        state.units().iter().any(|unit| unit.id == weakest),
        "premise: the focus lives"
    );
    assert!(attacks(&opponent.act(&state, &mut OwnEvents::default())).is_empty());
}

#[test]
fn mirrored_seats_focus_alike_at_every_rung() {
    // Two raids, one on each base, far enough apart on an arena drawn out in
    // the middle that each defense meets only the raiders at its own base.
    // No workers, so every rung's orders go to the defense and its focus.
    let mut scenario = super::missions::widened(arena(0), 12, 10);
    scenario.units.clear();
    scenario.units.extend([
        unit(0, UnitKind::Sentinel, 7, 1),
        unit(0, UnitKind::Sentinel, 8, 1),
        unit(1, UnitKind::Sentinel, 26, 10),
        unit(1, UnitKind::Sentinel, 25, 10),
        unit(1, UnitKind::Sentinel, 9, 1),
        unit(1, UnitKind::Sentinel, 10, 1),
        unit(0, UnitKind::Sentinel, 24, 10),
        unit(0, UnitKind::Sentinel, 23, 10),
    ]);
    let state = scenario.build().unwrap();
    let state = wounded(&state, at(&state, 9, 1), 20);
    let state = wounded(&state, at(&state, 24, 10), 20);
    for config in [veteran(), config(), scrapheap()] {
        let west = seat_with(&scenario, 0, config).act(&state, &mut OwnEvents::default());
        let east = seat_with(&scenario, 1, config).act(&state, &mut OwnEvents::default());
        assert_eq!(attacks(&west).len(), 1, "{west:?}");
        assert_eq!(mirror(&state, west), east);
    }
}

#[test]
fn checkpoints_reject_foreign_scouting_and_stray_focus() {
    let (scenario, state) = scouting(STALE);
    let mut opponent = seat(&scenario, 0);
    opponent.act(&state, &mut OwnEvents::default());
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let rejected = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut json = json.clone();
        edit(&mut json);
        let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
        Opponent::restore(&checkpoint, &scenario, &state, map(&scenario))
            .err()
            .unwrap()
    };
    assert_eq!(
        rejected(&|json| json["memory"]["scouted"] = serde_json::json!([0, 0])),
        "checkpoint scouting memory does not fit the map"
    );
    let mut focused = json.clone();
    focused["missions"]["list"][0]["task"]["focus"] = 3.into();
    assert!(
        serde_json::from_value::<Checkpoint>(focused).is_err(),
        "a scout has no focus"
    );
    assert_eq!(
        rejected(&|json| json["missions"]["list"][0]["task"]["point"] = 99.into()),
        "checkpoint mission could not have been recorded",
        "a point the map does not have"
    );
}

#[test]
fn a_defense_that_stops_fighting_trades_its_focus_for_the_way_home() {
    let (scenario, state, _) = skirmish([(8, 5), (8, 6)], 55);
    let mut opponent = seat_with(&scenario, 0, veteran());
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert_eq!(attacks(&commands).len(), 1, "premise: focused");

    let mut calm = scenario.clone();
    calm.units.truncate(calm.units.len() - 2);
    let mut state = calm.build().unwrap();
    advance_to(&mut state, 12, &[]);
    let mut members = vec![at(&state, 8, 5), at(&state, 8, 6)];
    members.sort_unstable();
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let sent = runs(&commands);
    assert_eq!(sent.len(), 1, "{commands:?}");
    assert_eq!(sent[0].0, members);
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    assert_eq!(json["missions"]["list"][0]["task"]["phase"], "recover");
}

#[test]
fn air_defenders_guard_the_building_a_flyer_raids() {
    let mut scenario = arena(0);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Fabricator,
        x: 12,
        y: 8,
    });
    scenario.units.extend([
        unit(0, UnitKind::Sentinel, 11, 9),
        unit(1, UnitKind::Buzzard, 17, 10),
    ]);
    let state = scenario.build().unwrap();
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let [(_, goal)] = &advances(&commands)[..] else {
        panic!("{commands:?}");
    };
    let size = BuildingKind::Fabricator.size();
    assert_eq!(
        gap(TilePos::new(12, 8), size, *goal, (1, 1)),
        0,
        "the defenders wait beside the raided Fabricator, not the Foundry"
    );
}

#[test]
fn an_air_scout_replaces_a_surveyor_that_cannot_reach() {
    let mut scenario = field();
    scenario.players[0].scrap = 1_000;
    for (row, cols) in [(19, "###"), (20, "#.#"), (21, "###")] {
        scenario.map[row].replace_range(19..22, cols);
    }
    scenario.units.push(unit(0, UnitKind::Surveyor, 20, 20));
    scenario.buildings.extend([
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Fabricator,
            x: 6,
            y: 16,
        },
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Airworks,
            x: 10,
            y: 16,
        },
    ]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let trained = trains(&seat(&scenario, 0).act(&state, &mut OwnEvents::default()));
    assert!(
        trained.iter().any(|(_, kind)| *kind == UnitKind::Kestrel),
        "{trained:?}"
    );
}

#[test]
fn a_scout_kept_off_a_guarded_point_still_sees_it_and_moves_on() {
    // A Turret behind the East start covers it, so the Surveyor can only
    // look on from outside the Turret's reach.
    let mut scenario = field();
    scenario.units.push(unit(0, UnitKind::Surveyor, 6, 9));
    scenario.buildings.push(BuildingSpec {
        player: 1,
        kind: BuildingKind::Turret,
        x: 46,
        y: 12,
    });
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let surveyor = at(&state, 6, 9);
    let mut opponent = seat(&scenario, 0);
    let mut events = OwnEvents::default();
    let mut done = false;
    while !done && state.current_tick() < STALE + 3_000 {
        let commands = opponent.act(&state, &mut events);
        done = looks(&commands)
            .iter()
            .any(|(units, goal)| units == &[surveyor] && goal.x < 24);
        let report = state.tick(&commands);
        done |= report.events.iter().any(|event| {
            matches!(event, Event::OrderStalled { unit, reason: StallReason::SafeVantage, .. }
                if *unit == surveyor)
        });
        events.record(PlayerId(0), &state, &report.events);
    }
    assert!(done, "the Surveyor stopped short or turned for home");
    let (width, height) = BuildingKind::Foundry.size();
    assert!(
        (0..height).any(|dy| (0..width).any(|dx| state
            .vision(PlayerId(0))
            .visible(TilePos::new(43 + dx, 11 + dy)))),
        "the scout stopped where it sees the start itself"
    );
    assert_eq!(
        state.unit(surveyor).unwrap().hp,
        UnitKind::Surveyor.stats().max_hp
    );
    while !opponent.decision_due(&state) {
        state.tick(&[]);
    }
    let (commands, trace) = opponent.act_traced(&state, &mut events);
    assert!(
        scouts(&trace.unwrap().missions).is_empty(),
        "the one point counts as seen"
    );
    assert!(looks(&commands).is_empty(), "{commands:?}");
}

#[test]
fn the_mission_cap_holds_back_a_scout() {
    let cap = crate::missions::MISSION_CAP;
    let mut scenario = field();
    scenario.players[0].scrap = 1_000;
    scenario.units.push(unit(0, UnitKind::Surveyor, 6, 9));
    for index in 0..cap {
        let (x, y) = cap_spot(index);
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let home = foundries(&state, PlayerId(0))[0];
    let list: Vec<serde_json::Value> = (0..cap)
        .map(|index| {
            let (x, y) = cap_spot(index);
            serde_json::json!({
                "id": index,
                "task": {"task": "defend", "asset": home.0, "phase": {"engage": {"focus": null}}},
                "since": STALE,
                "units": [at(&state, x, y)],
                "goal": {"x": 6, "y": 11},
            })
        })
        .collect();
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({"next": cap, "list": list, "waiting": null});
    });
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert_eq!(missions.len(), cap);
    assert!(scouts(&missions).is_empty());
    assert!(
        trains(&commands)
            .iter()
            .all(|(_, kind)| *kind != UnitKind::Surveyor),
        "a scout no mission could take is not trained: {commands:?}"
    );
    assert!(Opponent::restore(&opponent.checkpoint(), &scenario, &state, map(&scenario)).is_ok());
}

#[test]
fn a_scout_at_many_points_leaves_room_to_defend() {
    let scouting = 16;
    let mut scenario = field();
    garrison(&mut scenario);
    for index in 0..scouting {
        scenario
            .units
            .push(unit(0, UnitKind::Kestrel, 20 + index % 8, 2 + index / 8));
    }
    scenario.units.push(unit(1, UnitKind::Sentinel, 8, 11));
    let state = scenario.build().unwrap();
    let list: Vec<serde_json::Value> = (0..scouting)
        .map(|index: i32| {
            serde_json::json!({
                "id": index,
                "task": {"task": "scout", "point": 0},
                "since": 0,
                "units": [at(&state, 20 + index % 8, 2 + index / 8)],
                "goal": {"x": 42, "y": 11},
            })
        })
        .collect();
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({"next": scouting, "list": list, "waiting": null});
    });
    let (_, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert!(
        missions
            .iter()
            .any(|mission| matches!(mission.kind, MissionKind::Defend { .. })),
        "{missions:?}"
    );
}

/// The field with two West Kestrels and East Flakhounds across the middle,
/// out of sight of the East start, and scrap beside the West Foundry, so its
/// workers mine rather than go looking for scrap.
fn flak_crossing() -> Scenario {
    let mut scenario = field();
    scenario.map[11].replace_range(6..7, "s");
    scenario.units.push(unit(0, UnitKind::Kestrel, 6, 9));
    scenario.units.push(unit(0, UnitKind::Kestrel, 6, 13));
    for y in 9..=13 {
        scenario.units.push(unit(1, UnitKind::Flakhound, 24, y));
    }
    scenario
}

#[test]
fn a_scout_lost_on_the_way_waits_out_its_point_before_another_goes() {
    let scenario = flak_crossing();
    let mut state = scenario.build().unwrap();
    let kestrels = [at(&state, 6, 9), at(&state, 6, 13)];
    advance_to(&mut state, STALE, &[]);
    let mut opponent = seat(&scenario, 0);
    let alive = |state: &State, id: UnitId| state.units().iter().any(|unit| unit.id == id);
    let mut sent = Vec::new();
    while kestrels.iter().all(|id| alive(&state, *id)) {
        assert!(
            state.current_tick() < STALE + 1_200,
            "premise: the scout is shot down"
        );
        let commands = opponent.act(&state, &mut OwnEvents::default());
        sent.extend(runs(&commands).into_iter().flat_map(|(units, _)| units));
        state.tick(&commands);
    }
    let lost = state.current_tick();
    let survivor = *kestrels.iter().find(|id| alive(&state, **id)).unwrap();
    assert!(!sent.contains(&survivor), "premise: one scout went");

    // The flak that shot it down is no army: the seat knows no armed enemy
    // unit, so the point is worth another look once what was seen there is
    // forgotten.
    let wait = crate::memory::UNIT_TICKS;
    while state.current_tick() < lost + wait - 24 {
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        assert!(
            runs(&commands)
                .iter()
                .all(|(units, _)| !units.contains(&survivor)),
            "tick {}: the other scout is sent after it",
            state.current_tick()
        );
        assert!(trace.is_none_or(|trace| scouts(&trace.missions).is_empty()));
        state.tick(&commands);
    }
    let mut goes = false;
    while !goes && state.current_tick() < lost + wait + 600 {
        let commands = opponent.act(&state, &mut OwnEvents::default());
        goes = runs(&commands)
            .iter()
            .any(|(units, _)| units.contains(&survivor));
        state.tick(&commands);
    }
    assert!(goes, "once the point is stale again, the other scout goes");
}

#[test]
fn an_air_scout_flies_around_remembered_anti_air() {
    let scenario = flak_crossing();
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let staged = |remember: bool| {
        let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
            if remember {
                json["memory"]["units"] = remembered((9..=13).map(|y| {
                    let id = at(&state, 24, y).0;
                    (id, UnitKind::Flakhound, TilePos::new(24, y), STALE)
                }));
                json["memory"]["census"] = counted(&json["memory"]["units"]);
            }
        });
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let [mission] = scouts(&trace.unwrap().missions)[..] else {
            panic!("one scout");
        };
        (commands, mission.goal)
    };

    let (commands, goal) = staged(false);
    let [(ref scout, straight)] = runs(&commands)[..] else {
        panic!("premise: one order straight there: {commands:?}");
    };
    assert_eq!(straight, goal);
    let kestrel = scout[0];

    let (commands, goal) = staged(true);
    let sent = commands_of(&commands, |command| match command {
        Command::Run { units, goal, queue } if *units == [kestrel] => Some((*goal, *queue)),
        _ => None,
    });
    let [(via, false), (last, true)] = sent[..] else {
        panic!("{sent:?}");
    };
    assert_eq!(last, goal);
    assert!(
        (via.y - 11).abs() > 7,
        "the detour passes the Flakhounds out of reach: {via:?}"
    );
}

#[test]
fn no_surveyor_is_trained_for_a_point_across_a_chasm() {
    let mut scenario = field();
    scenario.players[0].scrap = 1_000;
    for row in &mut scenario.map[1..23] {
        row.replace_range(16..32, &"~".repeat(16));
    }
    scenario.units.push(unit(0, UnitKind::Surveyor, 6, 9));
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert!(
        scouts(&trace.unwrap().missions).is_empty(),
        "premise: the Surveyor cannot go"
    );
    assert!(
        trains(&commands)
            .iter()
            .all(|(_, kind)| *kind != UnitKind::Surveyor),
        "another could not go either: {commands:?}"
    );
}

#[test]
fn a_heavy_first_gun_keeps_its_own_aim_out_of_the_weakest_focus() {
    let (mut scenario, _, _) = skirmish([(8, 5), (8, 6)], 20);
    // In reach of the raiders, it would join a focus it could fire on; two
    // more raiders make the defense take every West gun.
    scenario.units.extend([
        unit(0, UnitKind::Piledriver, 6, 4),
        unit(1, UnitKind::Sentinel, 11, 5),
        unit(1, UnitKind::Sentinel, 11, 6),
    ]);
    let state = scenario.build().unwrap();
    let weakest = at(&state, 10, 5);
    let state = wounded(&state, weakest, 20);
    let gun = at(&state, 6, 4);
    let commands = seat_with(&scenario, 0, veteran()).act(&state, &mut OwnEvents::default());
    let focus = attacks(&commands);
    assert!(
        hunts(&commands)
            .iter()
            .any(|(units, _)| units.contains(&gun)),
        "premise: the Piledriver defends: {commands:?}"
    );
    assert!(
        focus
            .iter()
            .any(|(_, target)| *target == AttackTarget::Unit(weakest)),
        "premise: its fellow defenders focus: {commands:?}"
    );
    assert!(
        focus.iter().all(|(units, _)| !units.contains(&gun)),
        "the Piledriver picks its own: {commands:?}"
    );
}

#[test]
fn a_standing_scout_sets_out_at_the_first_decision() {
    let mut scenario = field();
    scenario.units.push(unit(0, UnitKind::Surveyor, 5, 11));
    let state = scenario.build().unwrap();
    let surveyor = at(&state, 5, 11);
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert!(
        commands.iter().any(|command| matches!(
            &command.command,
            Command::Scout { units, .. } if units.contains(&surveyor)
        )),
        "{commands:?}"
    );
    assert!(!scouts(&trace.unwrap().missions).is_empty());
    assert!(
        trains(&commands)
            .iter()
            .all(|(_, kind)| *kind != UnitKind::Surveyor),
        "no second scout is trained for places never seen yet"
    );
}

#[test]
fn a_scout_with_nothing_left_to_see_comes_home() {
    // The East start is the field's one place to see. Once the Surveyor has
    // seen it, standing there would keep it fresh in its own sight, so the
    // Surveyor comes back beside its Foundry instead, by a scout's way, which
    // keeps off known guns.
    let (scenario, mut state) = scouting(STALE);
    let surveyor = at(&state, 6, 9);
    let beside = super::missions::beside_foundry(&state, 0, None);
    let mut opponent = seat(&scenario, 0);
    let mut events = OwnEvents::default();
    let mut looked = false;
    let mut home = false;
    while !home && state.current_tick() < STALE + 4_000 {
        let commands = opponent.act(&state, &mut events);
        for (units, goal) in looks(&commands) {
            if units == [surveyor] {
                looked |= !beside.contains(&goal);
                home |= beside.contains(&goal);
            }
        }
        let report = state.tick(&commands);
        events.record(PlayerId(0), &state, &report.events);
    }
    assert!(looked, "premise: the Surveyor went to look");
    assert!(home, "the Surveyor is sent home");
}

#[test]
fn a_scout_that_finds_no_safe_view_counts_its_point_as_seen() {
    // Halfway to the East start, out of home and before seeing it, the
    // Surveyor reports no safe view of it. The start counts as seen, so the Surveyor is not
    // sent on toward it and, with nothing else to see, comes home.
    let (scenario, mut state) = scouting(STALE);
    let surveyor = at(&state, 6, 9);
    let mut opponent = seat(&scenario, 0);
    let mut events = OwnEvents::default();
    let commands = opponent.act(&state, &mut events);
    assert_eq!(looks(&commands).len(), 1, "premise: the Surveyor sets out");
    state.tick(&commands);
    let x = |state: &State| TilePos::containing(state.unit(surveyor).unwrap().pos).x;
    while x(&state) < 24 || !opponent.decision_due(&state) {
        assert!(state.current_tick() < STALE + 2_000, "premise: halfway");
        let commands = opponent.act(&state, &mut events);
        state.tick(&commands);
    }
    assert_eq!(scouts(&opponent.missions()).len(), 1, "premise: still out");
    let pos = state.unit(surveyor).unwrap().pos;
    events.record(
        PlayerId(0),
        &state,
        &[Event::OrderStalled {
            unit: surveyor,
            player: PlayerId(0),
            pos,
            reason: StallReason::NoSafeVantage,
        }],
    );
    let (commands, trace) = opponent.act_traced(&state, &mut events);
    assert!(scouts(&trace.unwrap().missions).is_empty(), "{commands:?}");
    let beside = super::missions::beside_foundry(&state, 0, None);
    let sent: Vec<TilePos> = looks(&commands)
        .into_iter()
        .filter(|(units, _)| units == &[surveyor])
        .map(|(_, goal)| goal)
        .collect();
    assert_eq!(sent.len(), 1, "{commands:?}");
    assert!(beside.contains(&sent[0]), "not sent on, but home: {sent:?}");
}

#[test]
fn a_scout_out_of_time_before_it_sees_its_point_keeps_going() {
    // The Surveyor is halfway out to the East start and has been on its way
    // longer than a scout may take: the start counts as seen for the next
    // scout's sake, but this one is not called home before it gets there.
    let mut scenario = field();
    scenario.units.push(unit(0, UnitKind::Surveyor, 24, 9));
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, STALE, &[]);
    let surveyor = at(&state, 24, 9);
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {"task": "scout", "point": 0},
                "since": 0,
                "units": [surveyor],
                "goal": {"x": 42, "y": 11},
            }],
            "waiting": null,
        });
    });
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert!(scouts(&trace.unwrap().missions).is_empty(), "{commands:?}");
    assert!(
        looks(&commands)
            .iter()
            .chain(&runs(&commands))
            .all(|(units, _)| units != &[surveyor]),
        "{commands:?}"
    );
}

#[test]
fn search_points_turn_onto_themselves_with_a_half_turned_map() {
    // The arena and its widened form are the same after a half-turn, but
    // neither is a whole number of Surveyor sights across.
    for scenario in [arena(0), super::missions::widened(arena(0), 12, 20)] {
        let map = MapModel::from_scenario(&scenario).unwrap();
        let (width, height) = map.size();
        let (foundry_width, foundry_height) = BuildingKind::Foundry.size();
        let search: Vec<TilePos> = crate::missions::points(&map, PlayerId(0))
            .iter()
            .filter(|point| point.search)
            .map(|point| point.anchor)
            .collect();
        assert!(!search.is_empty(), "premise: the map has search points");
        for anchor in &search {
            let turned = TilePos::new(
                width - foundry_width - anchor.x,
                height - foundry_height - anchor.y,
            );
            assert!(search.contains(&turned), "{anchor:?} has no {turned:?}");
        }
    }
}

#[test]
fn an_island_in_a_wide_pit_has_a_search_point() {
    // A pit splits the field, and an island in it holds room for one
    // Foundry, farther than a Surveyor sees from any open ground.
    let island = TilePos::new(22, 9);
    let mut scenario = super::missions::widened(arena(0), 12, 20);
    for (y, row) in scenario.map.iter_mut().enumerate() {
        let y = i32::try_from(y).unwrap();
        *row = row
            .chars()
            .enumerate()
            .map(|(x, glyph)| {
                let tile = TilePos::new(i32::try_from(x).unwrap(), y);
                let on =
                    (0..2).contains(&(tile.x - island.x)) && (0..2).contains(&(tile.y - island.y));
                match glyph {
                    '#' => glyph,
                    _ if on => '.',
                    _ if (12..33).contains(&tile.x) => '~',
                    _ => glyph,
                }
            })
            .collect();
    }
    let map = MapModel::from_scenario(&scenario).unwrap();
    let ground = map.component(island);
    assert!(
        ground.is_some() && ground != map.component(TilePos::new(3, 5)),
        "premise: the island is ground of its own"
    );
    assert!(
        crate::missions::points(&map, PlayerId(0))
            .iter()
            .any(|point| point.search && map.component(point.anchor) == ground)
    );
}

#[test]
fn an_army_that_knows_no_enemy_building_sends_a_scout_searching() {
    // West saw East's start lately and found nothing there; East has
    // rebuilt elsewhere, out of sight. With an army to attack with and no
    // target it knows, West's Surveyor searches the field. With no such
    // army, it waits for the start to go stale, which, knowing no armed
    // enemy unit, is once what it saw there is forgotten.
    let searches = |army: bool| {
        let mut scenario = field();
        scenario.units.push(unit(0, UnitKind::Surveyor, 6, 9));
        if army {
            for x in 4..12 {
                scenario.units.push(unit(0, UnitKind::Lancer, x, 14));
            }
        }
        scenario
            .buildings
            .push(building(1, BuildingKind::Foundry, 40, 19));
        let mut state = scenario.build().unwrap();
        advance_to(&mut state, STALE, &[]);
        let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
            json["memory"]["scouted"] = scouted(&scenario, STALE - crate::memory::UNIT_TICKS + 12);
        });
        looks(&opponent.act(&state, &mut OwnEvents::default()))
    };
    let [(_, goal)] = &searches(true)[..] else {
        panic!("one scout searches");
    };
    assert!(goal.chebyshev(TilePos::new(43, 11)) > 4, "{goal:?}");
    assert!(searches(false).is_empty(), "no army, no search");
}

#[test]
fn the_top_rung_focuses_the_raider_whose_fire_it_stops_soonest() {
    // At three tenths of its health the Warden still hits far harder than
    // the Sentinel at 40 of 60: killing it first stops more fire for the
    // shooting it takes. Veteran takes the Sentinel, nearer dying.
    let three_tenths = UnitKind::Warden.stats().max_hp * 3 / 10;
    let (scenario, state, [warden, sentinel]) = wounded_raiders(three_tenths, 40);
    assert_eq!(
        focused(&scenario, &state, rung(BotDifficulty::Prime)),
        AttackTarget::Unit(warden)
    );
    assert_eq!(
        focused(&scenario, &state, veteran()),
        AttackTarget::Unit(sentinel)
    );
}

/// West's attack in its fight, four Sentinels at `west`, beside East's
/// `kind` at (30, 11), restored at `difficulty`: the scenario, the state,
/// the Sentinels and the opponent.
fn beside_a_structure(
    kind: BuildingKind,
    west: [(i32, i32); 4],
    difficulty: BotDifficulty,
) -> (Scenario, State, Vec<UnitId>, Opponent) {
    let mut scenario = field();
    for (x, y) in west {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    scenario.buildings.push(building(1, kind, 30, 11));
    scenario.players[0].bot_config = Some(rung(difficulty));
    let state = scenario.build().unwrap();
    let mut members: Vec<UnitId> = west.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    members.sort_unstable();
    let missions = serde_json::json!({
        "next": 1,
        "list": [{
            "id": 0,
            "task": {
                "task": "attack",
                "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                "phase": {"engage": {"focus": null, "progressed": 0}},
            },
            "since": 0,
            "units": members,
            "goal": {"x": 42, "y": 11},
        }],
    });
    // Busy in the fight, as an attack in contact is.
    let mut state = state;
    let opponent = super::attack::restaged(&scenario, &state, missions);
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Hunt {
            units: members.clone(),
            goal: TilePos::new(30, 11),
            queue: false,
        },
    }]);
    while !opponent.decision_due(&state) {
        state.tick(&[]);
    }
    (scenario, state, members, opponent)
}

#[test]
fn the_top_rung_focuses_an_armed_structure_its_members_reach() {
    let beside = [(28, 11), (28, 12), (29, 10), (29, 13)];
    let structure_attacks = |kind, west, difficulty| {
        let (_, state, members, mut opponent) = beside_a_structure(kind, west, difficulty);
        let gun = state
            .buildings()
            .iter()
            .find(|b| b.kind == kind)
            .unwrap()
            .id;
        attacks(&opponent.act(&state, &mut OwnEvents::default()))
            .into_iter()
            .filter(|(_, target)| *target == AttackTarget::Building(gun))
            .map(|(units, _)| units == members)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        structure_attacks(BuildingKind::Turret, beside, BotDifficulty::Prime),
        [true],
        "both Sentinels on the Turret"
    );
    assert!(
        structure_attacks(BuildingKind::Turret, beside, BotDifficulty::Veteran).is_empty(),
        "below the top rung, focus fire takes units only"
    );
    assert!(
        structure_attacks(BuildingKind::Fabricator, beside, BotDifficulty::Prime).is_empty(),
        "an unarmed structure is no focus"
    );
    assert!(
        structure_attacks(
            BuildingKind::Turret,
            [(20, 11), (20, 12), (21, 10), (21, 13)],
            BotDifficulty::Prime
        )
        .is_empty(),
        "nor one out of reach"
    );
}

#[test]
fn a_structure_focus_is_saved_resumed_and_checked() {
    let (scenario, mut state, _, mut opponent) = beside_a_structure(
        BuildingKind::Turret,
        [(28, 11), (28, 12), (29, 10), (29, 13)],
        BotDifficulty::Prime,
    );
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let focus = &json["missions"]["list"][0]["task"]["phase"]["engage"]["focus"];
    assert_eq!(
        *focus,
        serde_json::json!({"structure": {"owner": 1, "building": "turret", "anchor": {"x": 30, "y": 11}}}),
        "{json}"
    );
    let mut forged = json.clone();
    forged["missions"]["list"][0]["task"]["phase"]["engage"]["focus"]["structure"]["anchor"]["x"] =
        serde_json::json!(i32::MIN);
    let checkpoint: Checkpoint = serde_json::from_value(forged).unwrap();
    assert!(
        Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).is_err(),
        "a structure off the map is refused"
    );
    let mut forged = json;
    forged["missions"]["list"][0]["task"]["phase"]["engage"]["focus"] =
        serde_json::json!({"building": 3});
    assert!(serde_json::from_value::<Checkpoint>(forged).is_err());
    state.tick(&commands);
    resumes_identically(&mut opponent, &scenario, &mut state, 60);
}

/// West's defense of nine Scuttlers before its Foundry, engaged, and East's
/// Lancers at `lancers`, with the state, the Lancers and the commands of its
/// look.
fn scuttlers_against(lancers: &[(i32, i32)]) -> (State, Vec<UnitId>, Vec<PlayerCommand>) {
    let mut scenario = field();
    let spots: Vec<(i32, i32)> = (10..=12)
        .flat_map(|y| (8..=10).map(move |x| (x, y)))
        .collect();
    for (x, y) in &spots {
        scenario.units.push(unit(0, UnitKind::Scuttler, *x, *y));
    }
    for (x, y) in lancers {
        scenario.units.push(unit(1, UnitKind::Lancer, *x, *y));
    }
    let state = scenario.build().unwrap();
    let home = state
        .buildings()
        .iter()
        .find(|b| b.player == PlayerId(0) && b.kind == BuildingKind::Foundry)
        .unwrap()
        .id;
    let mut members: Vec<UnitId> = spots.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    members.sort_unstable();
    let enemies: Vec<UnitId> = lancers.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {"task": "defend", "asset": home.0, "phase": {"engage": {"focus": null}}},
                "since": 0,
                "units": members,
                "goal": {"x": 9, "y": 11},
            }],
        });
    });
    let commands = opponent.act(&state, &mut OwnEvents::default());
    (state, enemies, commands)
}

#[test]
fn members_close_together_on_a_shooter_that_outranges_the_nearest() {
    // Three Lancers at the edge of a Scuttler bunch's reach outrange the
    // nearest Scuttlers; closing alone, each would die on the way in while
    // the rest stood by, so every Scuttler near enough closes with them:
    // two columns of three, the third standing too far off.
    let (state, lancers, commands) = scuttlers_against(&[(15, 10), (15, 11), (15, 12)]);
    let closing: Vec<(Vec<UnitId>, AttackTarget)> = attacks(&commands)
        .into_iter()
        .filter(|(_, target)| lancers.iter().any(|id| *target == AttackTarget::Unit(*id)))
        .collect();
    let [(units, _)] = &closing[..] else {
        panic!("{commands:?}");
    };
    let mut near: Vec<UnitId> = (10..=12)
        .flat_map(|y| (9..=10).map(move |x| (x, y)))
        .map(|(x, y)| at(&state, x, y))
        .collect();
    near.sort_unstable();
    assert_eq!(units, &near, "{commands:?}");
}

/// West's Buzzard and the commands of its look with the Buzzard and three
/// Sentinels defending its Foundry, engaged, against East's Flakhound four
/// tiles off the Buzzard, which outranges it, and with `flak`, an East Flak
/// Turret beside the Flakhound.
fn buzzard_against_flakhound(flak: bool) -> (UnitId, UnitId, Vec<PlayerCommand>) {
    let mut scenario = field();
    scenario.units.push(unit(0, UnitKind::Buzzard, 10, 11));
    for (x, y) in [(8, 10), (8, 11), (8, 12)] {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    scenario.units.push(unit(1, UnitKind::Flakhound, 14, 11));
    if flak {
        scenario
            .buildings
            .push(building(1, BuildingKind::FlakTurret, 16, 11));
    }
    let state = scenario.build().unwrap();
    let home = state
        .buildings()
        .iter()
        .find(|b| b.player == PlayerId(0) && b.kind == BuildingKind::Foundry)
        .unwrap()
        .id;
    let buzzard = at(&state, 10, 11);
    let mut members = vec![buzzard];
    members.extend([(8, 10), (8, 11), (8, 12)].map(|(x, y)| at(&state, x, y)));
    members.sort_unstable();
    let flakhound = at(&state, 14, 11);
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {"task": "defend", "asset": home.0, "phase": {"engage": {"focus": null}}},
                "since": 0,
                "units": members,
                "goal": {"x": 10, "y": 11},
            }],
        });
    });
    let commands = opponent.act(&state, &mut OwnEvents::default());
    (buzzard, flakhound, commands)
}

#[test]
fn an_aircraft_does_not_close_on_a_shooter_under_known_flak() {
    // A Flakhound outranges a Buzzard: in the open the Buzzard closes on
    // it, but not under a Flak Turret that would shoot it down on the way.
    let closes = |(buzzard, flakhound, commands): (UnitId, UnitId, Vec<PlayerCommand>)| {
        attacks(&commands).iter().any(|(units, aimed)| {
            *aimed == AttackTarget::Unit(flakhound) && units.contains(&buzzard)
        })
    };
    assert!(closes(buzzard_against_flakhound(false)), "premise");
    assert!(!closes(buzzard_against_flakhound(true)));
}
