use super::*;

/// An East building in the middle of the field, in sight of West raiders
/// standing near it.
const OUTPOST: TilePos = TilePos::new(22, 10);

/// West raider spots near the outpost.
const RAIDERS: [(i32, i32); 2] = [(18, 10), (18, 12)];

/// The field with West's garrison and West raiders of `kind` near an East
/// building of `outpost`.
fn outpost(kind: UnitKind, outpost: BuildingKind) -> Scenario {
    let mut scenario = field();
    garrison(&mut scenario);
    for (x, y) in RAIDERS {
        scenario.units.push(unit(0, kind, x, y));
    }
    scenario.buildings.push(BuildingSpec {
        player: 1,
        kind: outpost,
        x: OUTPOST.x,
        y: OUTPOST.y,
    });
    scenario
}

fn raid(missions: &[MissionStatus]) -> Option<MissionStatus> {
    missions
        .iter()
        .copied()
        .find(|mission| matches!(mission.kind, MissionKind::Raid { .. }))
}

fn raiders(state: &State) -> Vec<UnitId> {
    let mut ids: Vec<UnitId> = RAIDERS.iter().map(|(x, y)| at(state, *x, *y)).collect();
    ids.sort_unstable();
    ids
}

fn building_at(state: &State, anchor: TilePos) -> BuildingId {
    state
        .buildings()
        .iter()
        .find(|building| building.anchor == anchor)
        .unwrap()
        .id
}

/// The single staged raider an unguarded target needs, sent to `goal`.
fn one_raider(state: &State, sent: &[(Vec<UnitId>, TilePos)], goal: TilePos) -> bool {
    matches!(sent, [(units, to)] if units.len() == 1
        && raiders(state).contains(&units[0])
        && *to == goal)
}

#[test]
fn one_of_two_idle_scuttlers_raids_a_harvest_line_nobody_guards() {
    let scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let mission = raid(&trace.unwrap().missions).expect("a raid forms");
    assert_eq!(
        mission.kind,
        MissionKind::Raid {
            owner: PlayerId(1),
            building: BuildingKind::Foundry,
            anchor: OUTPOST,
        }
    );
    assert_eq!(mission.phase, Phase::Travel);
    let sent = hunts(&commands);
    assert!(
        one_raider(&state, &sent, mission.goal),
        "an unguarded line needs one raider: {sent:?}"
    );
}

#[test]
fn no_raid_sets_out_while_a_defense_is_under_way() {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    scenario.units.push(unit(1, UnitKind::Sentinel, 7, 11));
    let state = scenario.build().unwrap();
    let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert!(
        missions
            .iter()
            .any(|mission| matches!(mission.kind, MissionKind::Defend { .. })),
        "premise: {missions:?}"
    );
    assert!(raid(&missions).is_none(), "{missions:?}");
}

#[test]
fn a_quiet_local_guard_leaves_raiders_free_to_raid() {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    // A West expansion on the south of the field, out of the outpost's
    // threat gap, with Sentinels beside it, and an East Sentinel standing off
    // it: near enough to post a guard, too far to defend against.
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Foundry,
        x: 20,
        y: 20,
    });
    for x in 25..28 {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, 21));
    }
    scenario.units.push(unit(1, UnitKind::Sentinel, 33, 22));
    let state = scenario.build().unwrap();
    let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert!(
        missions
            .iter()
            .any(|mission| matches!(mission.kind, MissionKind::Defend { .. })
                && mission.phase == Phase::Guard),
        "premise: a quiet guard {missions:?}"
    );
    assert!(raid(&missions).is_some(), "{missions:?}");
}

#[test]
fn anti_air_beside_a_harvest_line_does_not_guard_it_from_scuttlers() {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    scenario
        .units
        .extend([7, 8, 14, 15].map(|y| unit(1, UnitKind::Flakhound, 20, y)));
    let state = scenario.build().unwrap();
    let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert!(raid(&missions).is_some(), "{missions:?}");
}

#[test]
fn an_outweighed_raid_turns_back_and_leaves_its_target_alone() {
    let scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    let state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    opponent.act(&state, &mut OwnEvents::default());
    let checkpoint = opponent.checkpoint();

    let mut guarded = scenario.clone();
    guarded.units.push(unit(1, UnitKind::Warden, 20, 11));
    let state = guarded.build().unwrap();
    let mut opponent = Opponent::restore(&checkpoint, &guarded, &state, map(&guarded)).unwrap();
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let mission = raid(&trace.unwrap().missions).expect("the raid is still under way");
    assert_eq!(mission.phase, Phase::Withdraw);
    let sent = runs(&commands);
    assert!(one_raider(&state, &sent, mission.goal), "{sent:?}");
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let raided = json["memory"]["raided"].to_string();
    assert!(raided.contains("\"x\":22"), "{raided}");
    let abandoned = json["memory"]["abandoned"].to_string();
    assert!(
        !abandoned.contains("\"x\":22"),
        "larger missions may still go after it: {abandoned}"
    );
}

#[test]
fn sappers_at_the_target_blow_it_up_whatever_stands_there() {
    let mut scenario = outpost(UnitKind::Sapper, BuildingKind::Fabricator);
    scenario.units.push(unit(1, UnitKind::Warden, 20, 11));
    let mut state = scenario.build().unwrap();
    let sappers = raiders(&state);
    let fabricator = building_at(&state, OUTPOST);
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Attack {
            units: sappers.clone(),
            target: AttackTarget::Building(fabricator),
            queue: false,
        },
    }]);
    while state.current_tick() < 12 {
        state.tick(&[]);
    }
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {
                    "task": "raid",
                    "target": {"owner": 1, "building": "fabricator", "anchor": {"x": 22, "y": 10}},
                    "phase": "strike",
                },
                "since": 0,
                "units": sappers,
                "goal": {"x": 21, "y": 10},
            }],
        });
    });
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert!(runs(&commands).is_empty(), "{commands:?}");
    let missions = trace.unwrap().missions;
    assert_eq!(
        raid(&missions).map(|mission| mission.phase),
        Some(Phase::Engage),
        "{missions:?} {commands:?}"
    );
}

#[test]
fn sappers_blow_up_a_lightly_defended_building() {
    let scenario = outpost(UnitKind::Sapper, BuildingKind::Fabricator);
    let state = scenario.build().unwrap();
    let fabricator = building_at(&state, OUTPOST);
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert!(raid(&trace.unwrap().missions).is_some());
    assert_eq!(
        attacks(&commands),
        [(raiders(&state), AttackTarget::Building(fabricator))]
    );
}

#[test]
fn bombers_too_few_for_a_strike_harry_a_harvest_line() {
    let scenario = outpost(UnitKind::Buzzard, BuildingKind::Foundry);
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert!(
        missions
            .iter()
            .all(|mission| !matches!(mission.kind, MissionKind::Strike { .. })),
        "premise: {missions:?}"
    );
    let mission = raid(&missions).expect("a raid forms");
    let sent = hunts(&commands);
    assert!(one_raider(&state, &sent, mission.goal), "{sent:?}");
}

/// An attack on the East start with eight West Sentinels, one still walking
/// in so the army keeps regrouping, a free Sapper, and a known East Turret
/// beside the target. The attack is in `phase`, with the Sapper a member
/// when `member`.
fn sapping(
    phase: &serde_json::Value,
    member: bool,
    since: u64,
) -> (State, Opponent, UnitId, Option<BuildingId>) {
    let (state, opponent, sappers, turrets) =
        besieging(phase, member, since, &[(40, 10)], &[(10, 12)], |_| {});
    (state, opponent, sappers[0], turrets.first().copied())
}

/// An attack on the East start with eight West Sentinels, one still walking
/// in so the army keeps regrouping, West Sappers on `sappers` (members when
/// `member`), known East Turrets on `turrets`, and `stage` applied to the
/// scenario. The attack is in `phase`. Returns the Sappers and Turrets.
fn besieging(
    phase: &serde_json::Value,
    member: bool,
    since: u64,
    turrets: &[(i32, i32)],
    sappers: &[(i32, i32)],
    stage: impl FnOnce(&mut Scenario),
) -> (State, Opponent, Vec<UnitId>, Vec<BuildingId>) {
    let mut scenario = field();
    let west: Vec<(i32, i32)> = (6..10).flat_map(|x| [(x, 9), (x, 10)]).collect();
    for (x, y) in &west {
        scenario.units.push(unit(0, UnitKind::Sentinel, *x, *y));
    }
    for (x, y) in sappers {
        scenario.units.push(unit(0, UnitKind::Sapper, *x, *y));
    }
    for (x, y) in turrets {
        scenario.buildings.push(BuildingSpec {
            player: 1,
            kind: BuildingKind::Turret,
            x: *x,
            y: *y,
        });
    }
    scenario.units.push(unit(0, UnitKind::Kestrel, 40, 12));
    stage(&mut scenario);
    let mut state = scenario.build().unwrap();
    let sentinels: Vec<UnitId> = west.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    let sappers: Vec<UnitId> = sappers.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    let turrets: Vec<BuildingId> = state
        .buildings()
        .iter()
        .filter(|building| building.kind == BuildingKind::Turret)
        .map(|building| building.id)
        .collect();
    state.tick(&[run(0, vec![sentinels[7]], 6, 14)]);
    while state.current_tick() < 12 {
        state.tick(&[]);
    }
    let mut members = sentinels;
    if member {
        members.extend(&sappers);
    }
    members.sort_unstable();
    let opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {
                    "task": "attack",
                    "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                    "phase": phase,
                },
                "since": since,
                "units": members,
                "goal": {"x": 11, "y": 11},
            }],
        });
    });
    (state, opponent, sappers, turrets)
}

/// Four East Turrets around the East start, in sight of the West Kestrel.
const RING: [(i32, i32); 4] = [(40, 10), (40, 14), (45, 8), (46, 15)];

#[test]
fn an_attack_takes_a_sapper_for_each_known_defense_around_its_target() {
    let spots: Vec<(i32, i32)> = (10..15).map(|x| (x, 12)).collect();
    let (state, mut opponent, sappers, _) = besieging(
        &serde_json::json!("recover"),
        false,
        12,
        &RING,
        &spots,
        |_| {},
    );
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let taken: Vec<UnitId> = runs(&commands)
        .into_iter()
        .flat_map(|(units, _)| units)
        .filter(|unit| sappers.contains(unit))
        .collect();
    assert_eq!(taken.len(), RING.len(), "{commands:?}");
}

#[test]
fn more_known_defenses_around_an_attack_s_target_train_more_sappers() {
    let trained = |turrets: &[(i32, i32)]| {
        let spots: Vec<(i32, i32)> = (10..13).map(|x| (x, 12)).collect();
        let (state, mut opponent, _, _) = besieging(
            &serde_json::json!("recover"),
            true,
            12,
            turrets,
            &spots,
            |scenario| {
                scenario.players[0].scrap = 1_000;
                scenario.buildings.push(BuildingSpec {
                    player: 0,
                    kind: BuildingKind::Fabricator,
                    x: 3,
                    y: 14,
                });
            },
        );
        trains(&opponent.act(&state, &mut OwnEvents::default()))
            .iter()
            .any(|(_, kind)| *kind == UnitKind::Sapper)
    };
    assert!(!trained(&RING[..3]), "three Sappers answer three Turrets");
    assert!(trained(&RING), "a fourth Turret wants a fourth Sapper");
}

#[test]
fn a_line_guarded_beyond_the_raiders_by_the_margin_draws_no_raid() {
    let raided = |guard: bool| {
        let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
        scenario.units.push(unit(0, UnitKind::Scuttler, 18, 11));
        if guard {
            scenario.units.push(unit(1, UnitKind::Sentinel, 24, 11));
        }
        let state = scenario.build().unwrap();
        let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
        raid(&trace.unwrap().missions).is_some()
    };
    assert!(raided(false), "premise: an unguarded line draws a raid");
    assert!(
        !raided(true),
        "three Scuttlers outweigh a Sentinel, but not by the margin"
    );
}

#[test]
fn scuttlers_leave_a_well_guarded_line_to_attacks_however_many_wait() {
    let raided = |guards: i32| {
        let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
        for y in 5..=16 {
            scenario.units.push(unit(0, UnitKind::Scuttler, 17, y));
        }
        for y in 10..10 + guards {
            scenario.units.push(unit(1, UnitKind::Sentinel, 24, y));
        }
        let state = scenario.build().unwrap();
        let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
        raid(&trace.unwrap().missions).is_some()
    };
    assert!(raided(1), "premise: a lightly guarded line draws a raid");
    assert!(
        !raided(3),
        "fourteen Scuttlers outweigh three Sentinels, but it is an attack's work"
    );
}

#[test]
fn scuttlers_leave_a_line_under_known_guns_however_many_wait() {
    let raided = |turret: bool| {
        let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
        for y in 5..=9 {
            scenario.units.push(unit(0, UnitKind::Scuttler, 17, y));
        }
        if turret {
            scenario.buildings.push(BuildingSpec {
                player: 1,
                kind: BuildingKind::Turret,
                x: 22,
                y: 13,
            });
        }
        let state = scenario.build().unwrap();
        let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
        raid(&trace.unwrap().missions).is_some()
    };
    assert!(raided(false), "premise: an unguarded line draws a raid");
    assert!(
        !raided(true),
        "seven Scuttlers outweigh one Turret, but it is an attack's work"
    );
}

#[test]
fn a_turret_out_of_reach_of_the_line_leaves_it_to_raiders() {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    // Scuttlers trade at half their price against a Turret, so a squad
    // brings many times its price to raid past one.
    for y in 2..=12 {
        scenario.units.push(unit(0, UnitKind::Scuttler, 17, y));
    }
    scenario.units.push(unit(0, UnitKind::Kestrel, 25, 8));
    scenario.buildings.push(BuildingSpec {
        player: 1,
        kind: BuildingKind::Turret,
        x: 29,
        y: 10,
    });
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    assert!(
        observation
            .enemy_buildings
            .iter()
            .any(|building| building.kind == BuildingKind::Turret),
        "premise: the Turret is known"
    );
    let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert!(raid(&trace.unwrap().missions).is_some());
}

#[test]
fn a_raid_sends_only_the_raiders_its_target_needs() {
    let spots = [(17, 10), (17, 11), (17, 12), (18, 11)];
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    for (x, y) in spots {
        scenario.units.push(unit(0, UnitKind::Scuttler, x, y));
    }
    scenario.units.push(unit(1, UnitKind::Sentinel, 24, 11));
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let mission = raid(&trace.unwrap().missions).expect("a raid forms");
    let [(sent, goal)] = &hunts(&commands)[..] else {
        panic!("{commands:?}");
    };
    assert_eq!(*goal, mission.goal);
    let worth = |count: usize| count as u64 * u64::from(UnitKind::Scuttler.stats().cost);
    assert!(
        worth(sent.len()) > u64::from(UnitKind::Sentinel.stats().cost),
        "the squad outweighs the guard: {sent:?}"
    );
    assert!(
        sent.len() < RAIDERS.len() + spots.len(),
        "the rest stay home: {sent:?}"
    );
}

#[test]
fn an_attack_on_a_defended_target_takes_free_sappers_along() {
    let (state, mut opponent, sapper, _) = sapping(&serde_json::json!("recover"), false, 12);
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert!(
        runs(&commands).iter().any(|(units, _)| *units == [sapper]),
        "{commands:?}"
    );
}

#[test]
fn a_fighting_attack_sends_its_sappers_at_the_nearest_defense() {
    let (state, mut opponent, sapper, turret) = sapping(
        &serde_json::json!({"engage": {"focus": null, "progressed": 12}}),
        true,
        12,
    );
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert_eq!(
        attacks(&commands),
        [(vec![sapper], AttackTarget::Building(turret.unwrap()))]
    );
}

#[test]
fn a_fighting_attack_s_sappers_keep_their_orders_when_it_regroups() {
    let (state, mut opponent, sapper, turret) = sapping(
        &serde_json::json!({"engage": {"focus": null, "progressed": 0}}),
        true,
        0,
    );
    let late = {
        let mut state = state.clone();
        while state.current_tick() < 3_612 {
            state.tick(&[]);
        }
        state
    };
    let commands = opponent.act(&late, &mut OwnEvents::default());
    assert!(
        attacks(&commands).contains(&(vec![sapper], AttackTarget::Building(turret.unwrap()))),
        "{commands:?}"
    );
    assert!(
        runs(&commands)
            .iter()
            .all(|(units, _)| !units.contains(&sapper)),
        "the retreat leaves the Sapper to its target: {commands:?}"
    );
}

#[test]
fn an_attack_ending_its_focus_leaves_its_sappers_to_their_work() {
    let (state, mut opponent, sapper, _) = sapping(
        &serde_json::json!({"engage": {"focus": {"unit": 999}, "progressed": 0}}),
        true,
        0,
    );
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let sent = hunts(&commands);
    assert!(
        sent.iter().any(|(units, _)| units.len() > 1),
        "premise: the army hunts on once its focus is gone: {commands:?}"
    );
    assert!(
        sent.iter().all(|(units, _)| !units.contains(&sapper)),
        "{commands:?}"
    );
}

#[test]
fn checkpoints_reject_impossible_raids() {
    let scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    let state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    opponent.act(&state, &mut OwnEvents::default());
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let restore = |json: serde_json::Value| {
        let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
        Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).map(|_| ())
    };
    assert!(restore(json.clone()).is_ok());
    let mut off_map = json.clone();
    off_map["missions"]["list"][0]["task"]["target"]["anchor"]["x"] = 99.into();
    assert!(restore(off_map).is_err());
}

#[test]
fn mirrored_seats_raid_alike() {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    for (x, y) in GARRISON {
        scenario
            .units
            .push(unit(1, UnitKind::Sentinel, 48 - 1 - x, 24 - 1 - y));
    }
    for (x, y) in RAIDERS {
        scenario
            .units
            .push(unit(1, UnitKind::Scuttler, 48 - 1 - x, 24 - 1 - y));
    }
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Foundry,
        x: 48 - 2 - OUTPOST.x,
        y: 24 - 2 - OUTPOST.y,
    });
    let state = scenario.build().unwrap();
    let west = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let east = seat(&scenario, 1).act(&state, &mut OwnEvents::default());
    assert!(
        !hunts(&west).is_empty() || !runs(&west).is_empty(),
        "premise: {west:?}"
    );
    assert_eq!(mirror(&state, west), east);
}

#[test]
fn raiders_of_two_kinds_raid_distinct_targets_at_once() {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    for (x, y) in [(17, 10), (17, 12)] {
        scenario.units.push(unit(0, UnitKind::Sapper, x, y));
    }
    scenario.buildings.push(BuildingSpec {
        player: 1,
        kind: BuildingKind::Foundry,
        x: OUTPOST.x,
        y: OUTPOST.y + 4,
    });
    let state = scenario.build().unwrap();
    let trace = seat(&scenario, 0)
        .act_traced(&state, &mut OwnEvents::default())
        .1
        .unwrap();
    let raids: Vec<MissionStatus> = trace
        .missions
        .into_iter()
        .filter(|mission| matches!(mission.kind, MissionKind::Raid { .. }))
        .collect();
    let [first, second] = raids[..] else {
        panic!("{raids:?}");
    };
    assert_ne!(first.kind, second.kind, "each goes after its own target");
}

#[test]
fn defenses_remembered_out_of_sight_each_want_a_sapper() {
    let spots: Vec<(i32, i32)> = (10..13).map(|x| (x, 12)).collect();
    let (mut state, mut opponent, _, _) = besieging(
        &serde_json::json!("recover"),
        true,
        12,
        &RING,
        &spots,
        |scenario| {
            scenario.players[0].scrap = 1_000;
            scenario.buildings.push(BuildingSpec {
                player: 0,
                kind: BuildingKind::Fabricator,
                x: 3,
                y: 14,
            });
        },
    );
    let kestrel = state
        .units()
        .iter()
        .find(|unit| unit.player == PlayerId(0) && unit.kind == UnitKind::Kestrel)
        .unwrap()
        .id;
    state.tick(&[run(0, vec![kestrel], 3, 3)]);
    let remembered = |state: &State| {
        ObservationData::fog_honest(state, PlayerId(0))
            .enemy_buildings
            .iter()
            .filter(|building| building.kind == BuildingKind::Turret && !building.seen)
            .count()
    };
    while remembered(&state) < RING.len() || !opponent.decision_due(&state) {
        assert!(
            state.current_tick() < 600,
            "premise: the Turrets drop out of sight"
        );
        state.tick(&[]);
    }
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert!(
        trains(&commands)
            .iter()
            .any(|(_, kind)| *kind == UnitKind::Sapper),
        "four remembered Turrets want a fourth Sapper"
    );
}

/// West's first decision with one Scuttler held by a defense, a known
/// enemy harvest line to raid and scrap to spare, its economy no larger than
/// an opening's, and an Airworks if `airworks`.
fn raid_stock(airworks: bool) -> Vec<PlayerCommand> {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    scenario.units.retain(|unit| (unit.x, unit.y) != RAIDERS[1]);
    scenario.units.push(harvester(0, 2, 2));
    scenario.players[0].scrap = 1_000;
    if airworks {
        scenario.buildings.push(BuildingSpec {
            player: 0,
            kind: BuildingKind::Airworks,
            x: 10,
            y: 18,
        });
    }
    let mut state = scenario.build().unwrap();
    let held = at(&state, RAIDERS[0].0, RAIDERS[0].1);
    advance_to(&mut state, 120, &[]);
    let home = foundries(&state, PlayerId(0))[0];
    let mut json = serde_json::to_value(seat(&scenario, 0).checkpoint()).unwrap();
    json["missions"] = serde_json::json!({
        "next": 1,
        "list": [{
            "id": 0,
            "task": {"task": "defend", "asset": home.0, "phase": "recover"},
            "since": 100,
            "units": [held],
            "goal": {"x": 6, "y": 11},
        }],
        "waiting": null,
    });
    let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
    let mut opponent = Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).unwrap();
    opponent.act(&state, &mut OwnEvents::default())
}

fn trains_scuttler(commands: &[PlayerCommand]) -> bool {
    trains(commands)
        .iter()
        .any(|(_, kind)| *kind == UnitKind::Scuttler)
}

#[test]
fn a_scuttler_another_mission_holds_leaves_the_raid_stock_short() {
    // An opening raids: the stock trains whatever the economy.
    let commands = raid_stock(false);
    assert!(trains_scuttler(&commands), "{commands:?}");
}

#[test]
fn an_airworks_ends_the_scuttler_raid_stock() {
    // Bombers take raiding over once the seat can train them.
    let commands = raid_stock(true);
    assert!(!trains_scuttler(&commands), "{commands:?}");
}

#[test]
fn sappers_raid_a_deep_bore_nobody_on_the_team_has_seen() {
    let bore = TilePos::new(36, 3);
    let mut scenario = field();
    garrison(&mut scenario);
    scenario.map[3].replace_range(36..37, "E");
    scenario.players[1].scrap = 1_000;
    // Its condition is unknown, so the raid brings blasts for full health.
    let spots = [(18, 10), (18, 12), (18, 14), (18, 16)];
    for (x, y) in spots {
        scenario.units.push(unit(0, UnitKind::Sapper, x, y));
    }
    for (kind, x, y) in [
        (BuildingKind::Extractor, bore.x, bore.y),
        (BuildingKind::Crucible, 44, 18),
    ] {
        scenario.buildings.push(BuildingSpec {
            player: 1,
            kind,
            x,
            y,
        });
    }
    let mut state = scenario.build().unwrap();
    let extractor = building_at(&state, bore);
    // The refit starts on tick 0; West's next decision is on tick 12.
    advance_to(
        &mut state,
        12,
        &[PlayerCommand {
            player: PlayerId(1),
            command: Command::UpgradeBuilding {
                building: extractor,
            },
        }],
    );
    assert_eq!(state.building(extractor).unwrap().tier, 1, "premise");
    assert!(!state.vision(PlayerId(0)).explored(bore), "premise");
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let mission = raid(&trace.unwrap().missions).expect("a raid forms");
    assert_eq!(
        mission.kind,
        MissionKind::Raid {
            owner: PlayerId(1),
            building: BuildingKind::Extractor,
            anchor: bore,
        }
    );
    let mut sappers: Vec<UnitId> = spots.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    sappers.sort_unstable();
    assert_eq!(
        attacks(&commands),
        [(
            sappers,
            AttackTarget::RememberedBuilding(aftermine_sim::RememberedBuilding {
                owner: PlayerId(1),
                building_kind: BuildingKind::Extractor,
                anchor: bore,
            })
        )]
    );
}

#[test]
fn a_raid_does_not_cross_a_line_held_on_its_way() {
    // The field drawn out between West's home and the raiders by the
    // outpost: the way back from it runs past four East Sentinels holding a
    // line, beyond the target's own guard but on the way, in a West scout's
    // sight. The raid stays home; with the way open it goes.
    let raids = |line: Option<bool>, config: BotConfig| {
        let mut scenario =
            super::missions::widened(outpost(UnitKind::Scuttler, BuildingKind::Foundry), 10, 20);
        scenario.units.push(unit(0, UnitKind::Surveyor, 23, 8));
        match line {
            Some(true) => {
                for (x, y) in [(25, 4), (25, 5), (26, 4), (26, 5)] {
                    scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
                }
            }
            Some(false) => {
                for (x, y) in [(25, 4), (25, 6)] {
                    scenario
                        .buildings
                        .push(building(1, BuildingKind::Turret, x, y));
                }
            }
            None => {}
        }
        let state = scenario.build().unwrap();
        let (_, trace) =
            seat_with(&scenario, 0, config).act_traced(&state, &mut OwnEvents::default());
        raid(&trace.unwrap().missions).is_some()
    };
    assert!(raids(None, config()), "premise: an open way is raided");
    assert!(
        !raids(Some(true), config()),
        "a line on the way keeps the raiders home"
    );
    assert!(
        !raids(Some(false), config()),
        "guns on the way keep the raiders home"
    );
}

#[test]
fn a_raider_drawn_past_its_target_runs_home_while_the_rest_strike_on() {
    // Two Scuttlers strike the outpost while a third has chased a fleeing
    // worker far past it: it runs home instead of on into the enemy's base.
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    scenario.units.push(unit(0, UnitKind::Scuttler, 36, 10));
    let mut state = scenario.build().unwrap();
    let striking = raiders(&state);
    let stray = at(&state, 36, 10);
    let mut members = striking.clone();
    members.push(stray);
    members.sort_unstable();
    // None idle: a raid all idle at its target is done.
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Hunt {
            units: members.clone(),
            goal: TilePos::new(21, 10),
            queue: false,
        },
    }]);
    while state.current_tick() < 12 {
        state.tick(&[]);
    }
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {
                    "task": "raid",
                    "target": {"owner": 1, "building": "foundry", "anchor": {"x": 22, "y": 10}},
                    "phase": "strike",
                },
                "since": 0,
                "units": members,
                "goal": {"x": 21, "y": 10},
            }],
        });
    });
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert!(
        runs(&commands).iter().any(|(units, _)| units == &[stray]),
        "{commands:?}"
    );
    assert!(
        runs(&commands)
            .iter()
            .all(|(units, _)| striking.iter().all(|raider| !units.contains(raider))),
        "{commands:?}"
    );
    let mission = raid(&trace.unwrap().missions).expect("the raid strikes on");
    assert_eq!(mission.phase, Phase::Engage);
    // It stays the raid's on its way, so nothing else takes it there.
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let units = json["missions"]["list"][0]["units"].to_string();
    assert!(units.contains(&stray.0.to_string()), "{units}");
}

#[test]
fn a_raider_still_on_its_way_in_is_not_sent_home() {
    // Two Scuttlers strike the outpost while a third, recruited from home,
    // is still walking in: far from the target, but on the near side of it,
    // so it keeps going.
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    scenario.units.push(unit(0, UnitKind::Scuttler, 6, 10));
    let mut state = scenario.build().unwrap();
    let striking = raiders(&state);
    let lagging = at(&state, 6, 10);
    let mut members = striking.clone();
    members.push(lagging);
    members.sort_unstable();
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Hunt {
            units: members.clone(),
            goal: TilePos::new(21, 10),
            queue: false,
        },
    }]);
    while state.current_tick() < 12 {
        state.tick(&[]);
    }
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {
                    "task": "raid",
                    "target": {"owner": 1, "building": "foundry", "anchor": {"x": 22, "y": 10}},
                    "phase": "strike",
                },
                "since": 0,
                "units": members,
                "goal": {"x": 21, "y": 10},
            }],
        });
    });
    let commands = opponent.act(&state, &mut OwnEvents::default());
    assert!(
        runs(&commands)
            .iter()
            .all(|(units, _)| !units.contains(&lagging)),
        "{commands:?}"
    );
}

#[test]
fn a_raider_that_ran_home_is_released_there() {
    // A raider that ran home from a chase leaves the raid once it stands idle
    // at home, so other missions can take it while the rest strike on.
    let strike = |extra: (i32, i32), hunting: bool| {
        let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
        scenario
            .units
            .push(unit(0, UnitKind::Scuttler, extra.0, extra.1));
        let mut state = scenario.build().unwrap();
        let extra = at(&state, extra.0, extra.1);
        let mut members = raiders(&state);
        let hunters = if hunting { vec![extra] } else { Vec::new() };
        members.push(extra);
        members.sort_unstable();
        let mut hunting: Vec<UnitId> = raiders(&state).into_iter().chain(hunters).collect();
        hunting.sort_unstable();
        state.tick(&[PlayerCommand {
            player: PlayerId(0),
            command: Command::Hunt {
                units: hunting,
                goal: TilePos::new(21, 10),
                queue: false,
            },
        }]);
        while state.current_tick() < 12 {
            state.tick(&[]);
        }
        let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
            json["missions"] = serde_json::json!({
                "next": 1,
                "list": [{
                    "id": 0,
                    "task": {
                        "task": "raid",
                        "target": {"owner": 1, "building": "foundry", "anchor": {"x": 22, "y": 10}},
                        "phase": "strike",
                    },
                    "since": 0,
                    "units": members,
                    "goal": {"x": 21, "y": 10},
                }],
            });
        });
        let commands = opponent.act(&state, &mut OwnEvents::default());
        let checkpoint = serde_json::to_value(opponent.checkpoint()).unwrap();
        let units: Vec<u32> =
            serde_json::from_value(checkpoint["missions"]["list"][0]["units"].clone()).unwrap();
        (extra, commands, units)
    };
    let (stray, commands, _) = strike((36, 10), true);
    let home = runs(&commands)
        .into_iter()
        .find(|(units, _)| units == &[stray])
        .expect("premise: the stray runs home")
        .1;
    let (back, _, units) = strike((home.x, home.y), false);
    assert!(!units.contains(&back.0), "{units:?}");
}

#[test]
fn scuttlers_raid_a_line_guarded_by_what_they_beat_but_not_by_what_beats_them() {
    // At an Aggressive seat a guard counts as light up to a little over a
    // Lancer's price. A lone Lancer is that cheap, but it outranges
    // Scuttlers, so it is no light guard for them; a lone Sentinel is.
    let raided = |guard: UnitKind| {
        let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
        for y in 5..=12 {
            scenario.units.push(unit(0, UnitKind::Scuttler, 17, y));
        }
        scenario.units.push(unit(1, guard, 24, 11));
        scenario.units.push(unit(0, UnitKind::Kestrel, 21, 8));
        let state = scenario.build().unwrap();
        let observation = ObservationData::fog_honest(&state, PlayerId(0));
        assert!(
            observation
                .enemy_units
                .iter()
                .any(|enemy| enemy.kind == guard),
            "premise: the guard is in sight"
        );
        let config = aftermine_sim::scenario::BotConfig::new(
            BotDifficulty::Veteran,
            aftermine_sim::scenario::BotStance::Aggressive,
            0,
        );
        let (_, trace) =
            seat_with(&scenario, 0, config).act_traced(&state, &mut OwnEvents::default());
        raid(&trace.unwrap().missions).is_some()
    };
    assert!(
        raided(UnitKind::Sentinel),
        "a Sentinel is a light guard for Scuttlers"
    );
    assert!(
        !raided(UnitKind::Lancer),
        "a Lancer is not, though it costs little more"
    );
}

/// Six West Scuttlers striking the outpost Foundry, with an East Lancer at
/// `lancer` and, with `turret`, an East Turret beside it. The commands of
/// West's decision, and the Lancer's id.
fn struck_from_range(
    lancer: (i32, i32),
    turret: bool,
) -> (Vec<PlayerCommand>, UnitId, Vec<UnitId>) {
    let mut scenario = outpost(UnitKind::Scuttler, BuildingKind::Foundry);
    let extra = [(19, 10), (19, 11), (19, 12), (18, 11)];
    for (x, y) in extra {
        scenario.units.push(unit(0, UnitKind::Scuttler, x, y));
    }
    scenario
        .units
        .push(unit(1, UnitKind::Lancer, lancer.0, lancer.1));
    if turret {
        scenario.buildings.push(building(
            1,
            BuildingKind::Turret,
            lancer.0 - 1,
            lancer.1 - 1,
        ));
    }
    let mut state = scenario.build().unwrap();
    let mut members = raiders(&state);
    members.extend(extra.iter().map(|&(x, y)| at(&state, x, y)));
    members.sort_unstable();
    let lancer = at(&state, lancer.0, lancer.1);
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Hunt {
            units: members.clone(),
            goal: TilePos::new(21, 10),
            queue: false,
        },
    }]);
    while state.current_tick() < 12 {
        state.tick(&[]);
    }
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["missions"] = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {
                    "task": "raid",
                    "target": {"owner": 1, "building": "foundry", "anchor": {"x": 22, "y": 10}},
                    "phase": "strike",
                },
                "since": 0,
                "units": members,
                "goal": {"x": 21, "y": 10},
            }],
        });
    });
    (
        opponent.act(&state, &mut OwnEvents::default()),
        lancer,
        members,
    )
}

#[test]
fn raiders_a_lancer_outranges_close_on_it_then_strike_on() {
    let on = |commands: &[PlayerCommand], lancer: UnitId| {
        attacks(commands)
            .into_iter()
            .find(|(_, target)| *target == AttackTarget::Unit(lancer))
            .map(|(units, _)| units)
    };
    let (commands, lancer, members) = struck_from_range((15, 12), false);
    let closing = on(&commands, lancer).expect("they close on the Lancer");
    assert!(!closing.is_empty() && closing.iter().all(|id| members.contains(id)));
    assert!(
        hunts(&commands)
            .iter()
            .any(|(units, goal)| *units == closing && *goal == TilePos::new(21, 10)),
        "then strike on: {commands:?}"
    );
    let (commands, lancer, _) = struck_from_range((15, 12), true);
    assert_eq!(on(&commands, lancer), None, "not under a known gun");
    let (commands, lancer, _) = struck_from_range((8, 20), false);
    assert_eq!(on(&commands, lancer), None, "not one out of sight");
}
