use super::*;
use crate::Step;
use crate::investments::{self, ADOPT, Candidate, Investment, Situation};
use crate::memory::Memory;
use crate::profile::ResolvedProfile;
use crate::saving::Saving;
use aftermine_sim::scenario::{BotConfig, BotDifficulty};

/// The arena with both seats' Harvesters saturating their nodes, so a
/// Fabricator is worth saving for from the first decision.
fn saturated(scrap: u32) -> Scenario {
    let mut scenario = arena(scrap);
    scenario.units.extend(workforce(0));
    scenario.units.extend(workforce(1));
    scenario.units.extend(standing_army(0));
    scenario.units.extend(standing_army(1));
    scenario
}

#[test]
fn an_affordable_target_is_bought_before_production_spends_the_rest() {
    let scenario = saturated(400);
    let state = scenario.build().unwrap();
    let (commands, trace) =
        seat_with(&scenario, 0, thrifty()).act_traced(&state, &mut OwnEvents::default());
    let trace = trace.unwrap();
    assert_eq!(
        trace
            .target
            .and_then(|target| target.next)
            .map(|next| next.step),
        Some(Step::Build(BuildingKind::Fabricator)),
        "every first tech target starts with a Fabricator"
    );
    assert_eq!(builds(&commands).len(), 1);
    assert_eq!(builds(&commands)[0].0, BuildingKind::Fabricator);
    let foundry = foundries(&state, PlayerId(0))[0];
    assert_eq!(trains(&commands), [(foundry, UnitKind::Sentinel)]);
    assert_eq!(trace.protected, 0, "the purchase spent what was protected");
}

#[test]
fn production_never_spends_scrap_protected_for_the_target() {
    let scenario = saturated(100);
    let state = scenario.build().unwrap();
    let (commands, trace) =
        seat_with(&scenario, 0, thrifty()).act_traced(&state, &mut OwnEvents::default());
    let trace = trace.unwrap();
    assert!(trace.protected > 0);
    assert!(trace.bank >= UnitKind::Sentinel.stats().cost, "premise");
    assert!(trains(&commands).is_empty(), "{commands:?}");
    assert!(builds(&commands).is_empty(), "the target is not affordable");
}

#[test]
fn a_seat_without_harvesters_spends_protected_scrap_on_one() {
    let mut scenario = arena(60);
    scenario.units.retain(|unit| unit.player != 0);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 1_800, &[]);
    let bank = state.player(PlayerId(0)).scrap;
    let protected = bank.min(120);
    assert!(
        bank - protected < UnitKind::Harvester.stats().cost,
        "premise"
    );
    let mut checkpoint =
        serde_json::to_value(seat_with(&scenario, 0, thrifty()).checkpoint()).unwrap();
    checkpoint["saving"] = serde_json::json!({
        "protected": protected,
        "target": {"investment": {"tech": "fabricator"}, "attempt": null},
    });
    // Income that still wants the Fabricator.
    checkpoint["income"] = serde_json::json!({"previous": null, "per_minute": 400});
    let checkpoint: Checkpoint = serde_json::from_value(checkpoint).unwrap();
    let mut opponent = Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).unwrap();
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let foundry = foundries(&state, PlayerId(0))[0];
    assert_eq!(trains(&commands), [(foundry, UnitKind::Harvester)]);
    let left = bank - UnitKind::Harvester.stats().cost;
    assert_eq!(trace.unwrap().protected, protected.min(left));
}

#[test]
fn a_missing_purchase_keeps_the_target_and_tries_another_spot() {
    let scenario = saturated(400);
    let mut state = scenario.build().unwrap();
    let mut opponent = seat_with(&scenario, 0, thrifty());
    let mut events = OwnEvents::default();
    let (commands, trace) = opponent.act_traced(&state, &mut events);
    let first = builds(&commands);
    let target = trace.unwrap().target.map(|target| target.investment);
    assert!(target.is_some());
    assert_eq!(first.len(), 1);
    events.record(
        PlayerId(0),
        &state,
        &[Event::CommandRejected {
            player: PlayerId(0),
            reason: RejectReason::BadSite,
        }],
    );
    advance_to(&mut state, 12, &[]);
    let (commands, trace) = opponent.act_traced(&state, &mut events);
    let second = builds(&commands);
    assert_eq!(
        trace.unwrap().target.map(|target| target.investment),
        target
    );
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].0, first[0].0);
    assert_ne!(second[0].1, first[0].1);
}

#[test]
fn a_cancelled_site_is_bought_again_elsewhere() {
    let scenario = saturated(400);
    let mut state = scenario.build().unwrap();
    let mut opponent = seat_with(&scenario, 0, thrifty());
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let first = builds(&commands);
    state.tick(&commands);
    let site = state
        .buildings()
        .iter()
        .find(|building| {
            building.player == PlayerId(0) && building.kind == BuildingKind::Fabricator
        })
        .expect("the site was placed")
        .id;
    let cancel = PlayerCommand {
        player: PlayerId(0),
        command: Command::Cancel { building: site },
    };
    advance_to(&mut state, 12, &[cancel]);
    let second = builds(&opponent.act(&state, &mut OwnEvents::default()));
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].0, BuildingKind::Fabricator);
    assert_ne!(second[0].1, first[0].1);
}

/// A seat whose Fabricator builder started its site and was then stopped
/// beside it, on the next decision tick, with the builder.
fn stopped_builder() -> (State, crate::Opponent, UnitId) {
    let scenario = saturated(400);
    let mut state = scenario.build().unwrap();
    let mut opponent = seat_with(&scenario, 0, thrifty());
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let builder = commands
        .iter()
        .find_map(|command| match &command.command {
            Command::Build { units, .. } => Some(units[0]),
            _ => None,
        })
        .unwrap();
    state.tick(&commands);
    let hp = |state: &State| {
        ObservationData::fog_honest(state, PlayerId(0))
            .my_buildings
            .iter()
            .find(|building| building.kind == BuildingKind::Fabricator)
            .map(|building| building.hp)
    };
    let placed = hp(&state).unwrap();
    for _ in 0..600 {
        if hp(&state).unwrap() > placed {
            break;
        }
        state.tick(&[]);
    }
    assert!(hp(&state).unwrap() > placed, "premise: the builder started");
    let stop = PlayerCommand {
        player: PlayerId(0),
        command: Command::Stop {
            units: vec![builder],
        },
    };
    let next = state.current_tick().next_multiple_of(12);
    advance_to(&mut state, next, &[stop]);
    (state, opponent, builder)
}

#[test]
fn an_unattended_site_gets_a_builder() {
    let (state, mut opponent, _) = stopped_builder();
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert_eq!(
        builds(&commands),
        [(BuildingKind::Fabricator, first_site(&state))]
    );
    assert!(
        trace
            .unwrap()
            .purchases
            .iter()
            .all(|purchase| !matches!(purchase, Purchase::Build { .. })),
        "resuming costs nothing"
    );
}

#[test]
fn a_site_a_builder_found_no_route_to_waits_for_a_while() {
    let (state, mut opponent, builder) = stopped_builder();
    let mut events = OwnEvents::default();
    events.record(
        PlayerId(0),
        &state,
        &[Event::OrderStalled {
            unit: builder,
            player: PlayerId(0),
            pos: state.unit(builder).unwrap().pos,
            reason: StallReason::NoRoute,
        }],
    );
    let commands = opponent.act(&state, &mut events);
    assert!(
        builds(&commands)
            .iter()
            .all(|(kind, _)| *kind != BuildingKind::Fabricator),
        "{commands:?}"
    );
}

#[test]
fn no_builder_goes_back_to_a_site_where_a_raider_would_kill_it_first() {
    // An East Sentinel beside a West Turret site shoots its builder while
    // West's other Harvester, the one left to send back, mines out of the way.
    let site = TilePos::new(10, 3);
    let mut scenario = arena(400);
    scenario.units.push(unit(1, UnitKind::Sentinel, 12, 3));
    let mut state = scenario.build().unwrap();
    let (builder, spare, raider) = (at(&state, 7, 6), at(&state, 6, 6), at(&state, 12, 3));
    let order = |player: u8, command: Command| PlayerCommand {
        player: PlayerId(player),
        command,
    };
    state.tick(&[
        order(
            0,
            Command::Build {
                units: vec![builder],
                kind: BuildingKind::Turret,
                anchor: site,
                queue: false,
                defer: false,
            },
        ),
        order(
            0,
            Command::Harvest {
                units: vec![spare],
                node: TilePos::new(7, 9),
                queue: false,
            },
        ),
        order(
            1,
            Command::Attack {
                units: vec![raider],
                target: AttackTarget::Unit(builder),
                queue: false,
            },
        ),
    ]);
    while state.unit(builder).is_some() && state.current_tick() < 1_200 {
        state.tick(&[]);
    }
    assert!(
        state.unit(builder).is_none()
            && state
                .buildings()
                .iter()
                .any(|building| building.anchor == site && !building.built()),
        "premise: the builder fell, leaving its site"
    );
    let next = state.current_tick().next_multiple_of(12);
    advance_to(&mut state, next, &[]);
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands).iter().all(|(_, anchor)| *anchor != site),
        "{commands:?}"
    );
}

#[test]
fn a_site_the_fire_on_it_would_pull_down_is_cancelled() {
    let site = TilePos::new(10, 3);
    let mut scenario = arena(400);
    for (x, y) in [(12, 3), (12, 4), (12, 2), (11, 5)] {
        scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
    }
    let mut state = scenario.build().unwrap();
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Build {
            units: vec![at(&state, 7, 6)],
            kind: BuildingKind::Turret,
            anchor: site,
            queue: false,
            defer: false,
        },
    }]);
    let next = (state.current_tick() + 60).next_multiple_of(12);
    advance_to(&mut state, next, &[]);
    let id = state
        .buildings()
        .iter()
        .find(|building| building.anchor == site && !building.built())
        .expect("premise: the site stands unfinished")
        .id;
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        commands
            .iter()
            .any(|command| command.command == Command::Cancel { building: id }),
        "{commands:?}"
    );
}

/// `state` with `site` turned back into a site `progress` ticks of work in,
/// at `hp`.
fn raised(state: &State, site: BuildingId, hp: u32, progress: u32) -> State {
    let mut value = serde_json::to_value(state).unwrap();
    let entry = value["buildings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == site.0)
        .unwrap();
    entry["hp"] = hp.into();
    entry["phase"] = serde_json::json!({ "phase": "site", "progress": progress });
    serde_json::from_value(value).unwrap()
}

fn cancels(commands: &[PlayerCommand]) -> Vec<BuildingId> {
    commands_of(commands, |command| match command {
        Command::Cancel { building } => Some(*building),
        _ => None,
    })
}

#[test]
fn a_crew_that_outbuilds_the_fire_keeps_its_cradle() {
    // A Maw cradle half raised, its four Excavators at work, and a Sentinel
    // firing on it: the crew finishes it long before the Sentinel could pull
    // it down.
    let anchor = TilePos::new(6, 13);
    let mut scenario = field();
    scenario.map[4].replace_range(8..9, "E");
    scenario.players[0].scrap = UnitKind::Maw.stats().cost + 400;
    scenario
        .units
        .extend((5..9).map(|x| unit(0, UnitKind::Excavator, x, 17)));
    scenario.units.push(unit(1, UnitKind::Sentinel, 10, 14));
    scenario.buildings.extend([
        building(0, BuildingKind::Crucible, 3, 16),
        building(0, BuildingKind::Extractor, 8, 4),
    ]);
    let mut state = bored(&scenario);
    let crew: Vec<UnitId> = (5..9).map(|x| at(&state, x, 17)).collect();
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Build {
            units: crew,
            kind: BuildingKind::MawCradle,
            anchor,
            queue: false,
            defer: false,
        },
    }]);
    let cradle = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::MawCradle)
        .expect("premise: the cradle is placed")
        .id;
    let ramp = BuildingKind::MawCradle.base_stats().max_hp * 4 / 5;
    let build = BuildingKind::MawCradle
        .base_stats()
        .construction
        .build_ticks;
    let mut state = raised(&state, cradle, ramp / 4 + ramp / 2, build / 2);
    let next = state.current_tick().next_multiple_of(12);
    advance_to(&mut state, next, &[]);
    let observation = aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0));
    assert!(
        observation
            .my_units
            .iter()
            .filter(|unit| unit.site == Some(cradle))
            .count()
            == 4
            && !observation.enemy_units.is_empty(),
        "premise: the crew is at it under fire"
    );
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(!cancels(&commands).contains(&cradle), "{commands:?}");
}

#[test]
fn a_cradle_crew_goes_only_where_it_outlasts_the_fire() {
    // A Maw cradle a hundred ticks of work from done, its founder at it,
    // stands up to three Lancers, but their first volley kills any more
    // Excavators sent to finish it.
    let anchor = TilePos::new(6, 13);
    let mut scenario = field();
    scenario.map[4].replace_range(8..9, "E");
    scenario.players[0].scrap = UnitKind::Maw.stats().cost + 400;
    scenario
        .units
        .extend((1..5).map(|x| unit(0, UnitKind::Excavator, x, 21)));
    scenario.units.extend([
        unit(0, UnitKind::Excavator, 5, 17),
        unit(0, UnitKind::Kestrel, 11, 10),
    ]);
    for y in 13..16 {
        scenario.units.push(unit(1, UnitKind::Lancer, 12, y));
    }
    scenario.buildings.extend([
        building(0, BuildingKind::Crucible, 3, 16),
        building(0, BuildingKind::Extractor, 8, 4),
    ]);
    let mut state = bored(&scenario);
    let founder = at(&state, 5, 17);
    let order = |command: Command| PlayerCommand {
        player: PlayerId(0),
        command,
    };
    state.tick(&[order(Command::Build {
        units: vec![founder],
        kind: BuildingKind::MawCradle,
        anchor,
        queue: false,
        defer: false,
    })]);
    let next = state.current_tick().next_multiple_of(12);
    advance_to(&mut state, next, &[]);
    let cradle = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::MawCradle)
        .expect("premise: the cradle is placed")
        .id;
    let stats = BuildingKind::MawCradle.base_stats();
    let state = raised(
        &state,
        cradle,
        stats.max_hp - 100,
        stats.construction.build_ticks - 100,
    );
    let observation = aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0));
    assert!(
        observation.enemy_units.len() == 3
            && observation
                .my_units
                .iter()
                .filter(|unit| unit.site == Some(cradle))
                .count()
                == 1,
        "premise: the Lancers are in sight and only the founder is at the cradle"
    );
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands)
            .iter()
            .all(|(kind, _)| *kind != BuildingKind::MawCradle),
        "{commands:?}"
    );
    assert!(!cancels(&commands).contains(&cradle), "{commands:?}");
}

#[test]
fn a_nearly_finished_site_is_judged_by_its_work_not_its_wounds() {
    // A Turret twenty ticks of work from done, battered down to 150 health:
    // two Lancers cannot pull it down in the time left.
    let mut scenario = arena(400);
    scenario.units.extend([
        harvester(0, 9, 3),
        unit(1, UnitKind::Lancer, 13, 2),
        unit(1, UnitKind::Lancer, 13, 4),
    ]);
    scenario
        .buildings
        .push(building(0, BuildingKind::Turret, 10, 3));
    let state = scenario.build().unwrap();
    let id = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::Turret)
        .unwrap()
        .id;
    let build = BuildingKind::Turret.base_stats().construction.build_ticks;
    let state = raised(&state, id, 150, build - 20);
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(!cancels(&commands).contains(&id), "{commands:?}");
}

#[test]
fn a_site_behind_rock_is_kept_from_guns_that_cannot_hit_it() {
    let site = TilePos::new(10, 3);
    let cancelled = |walled: bool| {
        let mut scenario = arena(400);
        if walled {
            for row in &mut scenario.map[1..7] {
                row.replace_range(12..13, "#");
            }
        }
        scenario.units.push(unit(1, UnitKind::Lancer, 13, 3));
        let mut state = scenario.build().unwrap();
        state.tick(&[PlayerCommand {
            player: PlayerId(0),
            command: Command::Build {
                units: vec![at(&state, 7, 6)],
                kind: BuildingKind::Turret,
                anchor: site,
                queue: false,
                defer: false,
            },
        }]);
        let next = state.current_tick().next_multiple_of(12);
        advance_to(&mut state, next, &[]);
        let id = state
            .buildings()
            .iter()
            .find(|building| building.anchor == site && !building.built())
            .expect("premise: the site stands unfinished")
            .id;
        let observation =
            aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0));
        assert!(
            !observation.enemy_units.is_empty(),
            "premise: the seat sees the Lancer"
        );
        let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
        cancels(&commands).contains(&id)
    };
    assert!(cancelled(false), "premise: the Lancers would pull it down");
    assert!(!cancelled(true));
}

#[test]
fn every_doomed_site_is_cancelled_in_one_decision() {
    // Cancelling moves no unit, so it never waits on the allowance.
    let anchors = [
        TilePos::new(10, 2),
        TilePos::new(10, 5),
        TilePos::new(10, 8),
    ];
    let mut scenario = arena(600);
    scenario.units.push(harvester(0, 6, 7));
    for anchor in anchors {
        scenario
            .units
            .push(unit(1, UnitKind::Lancer, anchor.x + 3, anchor.y));
    }
    let mut state = scenario.build().unwrap();
    let builders = [at(&state, 7, 6), at(&state, 6, 6), at(&state, 6, 7)];
    let orders: Vec<PlayerCommand> = anchors
        .iter()
        .zip(builders)
        .map(|(anchor, builder)| PlayerCommand {
            player: PlayerId(0),
            command: Command::Build {
                units: vec![builder],
                kind: BuildingKind::Fabricator,
                anchor: *anchor,
                queue: false,
                defer: false,
            },
        })
        .collect();
    state.tick(&orders);
    // Fabricator sites stand up to the Lancers until Scrapheap's next
    // decision.
    advance_to(
        &mut state,
        crate::decision_interval(BotDifficulty::Scrapheap),
        &[],
    );
    let sites: Vec<BuildingId> = state
        .buildings()
        .iter()
        .filter(|building| building.kind == BuildingKind::Fabricator && !building.built())
        .map(|building| building.id)
        .collect();
    assert_eq!(sites.len(), 3, "premise");
    let commands = seat_with(&scenario, 0, rung(BotDifficulty::Scrapheap))
        .act(&state, &mut OwnEvents::default());
    let mut cancelled = cancels(&commands);
    cancelled.sort_unstable();
    assert_eq!(cancelled, sites, "{commands:?}");
}

#[test]
fn a_site_far_from_its_builder_must_outlast_the_walk() {
    // A fresh Turret beside an East Sentinel stands while an Excavator raises
    // it from the start; sent from across the arena, the Sentinel takes the
    // fifth of its health it stands at before the Excavator arrives.
    let anchor = TilePos::new(18, 2);
    let mut scenario = arena(400);
    scenario.units.extend([
        unit(0, UnitKind::Excavator, 17, 3),
        unit(0, UnitKind::Excavator, 1, 10),
        unit(1, UnitKind::Sentinel, 20, 2),
    ]);
    let state = scenario.build().unwrap();
    let observation = aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0));
    assert!(!observation.enemy_units.is_empty(), "premise");
    let excavator = |x: i32, y: i32| {
        observation
            .my_units
            .iter()
            .find(|unit| unit.tile == TilePos::new(x, y))
            .unwrap()
    };
    let map = map(&scenario);
    let stands = |builder: &aftermine_sim::observation::UnitObs| {
        crate::placement::stands(
            &observation,
            &map,
            &crate::memory::Memory::default(),
            crate::placement::Raising::fresh(BuildingKind::Turret, anchor),
            &[],
            &[builder],
        )
    };
    assert!(stands(excavator(17, 3)));
    assert!(!stands(excavator(1, 10)));
}

#[test]
fn a_worker_on_the_far_side_of_a_site_is_outside_a_gun_s_blind_ring() {
    // The Avalanche stands inside its blind ring of the footprint itself, but
    // a worker on the ring's far side lies in its range.
    let anchor = TilePos::new(10, 3);
    let mut scenario = arena(400);
    scenario.units.extend([
        unit(0, UnitKind::Excavator, 9, 2),
        unit(1, UnitKind::Avalanche, 14, 4),
    ]);
    let state = scenario.build().unwrap();
    let observation = aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0));
    assert!(!observation.enemy_units.is_empty(), "premise");
    let builder = observation
        .my_units
        .iter()
        .find(|unit| unit.kind == UnitKind::Excavator)
        .unwrap();
    let map = map(&scenario);
    assert!(
        !crate::placement::stands(
            &observation,
            &map,
            &crate::memory::Memory::default(),
            crate::placement::Raising::fresh(BuildingKind::Fabricator, anchor),
            &[],
            &[builder],
        ),
        "the Avalanche's shells find the Excavator"
    );
}

fn first_site(state: &State) -> TilePos {
    state
        .buildings()
        .iter()
        .find(|building| {
            building.player == PlayerId(0) && building.kind == BuildingKind::Fabricator
        })
        .unwrap()
        .anchor
}

#[test]
fn mirrored_seats_build_on_mirrored_spots() {
    let scenario = saturated(400);
    let state = scenario.build().unwrap();
    let west = builds(&seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default()));
    let east = builds(&seat_with(&scenario, 1, thrifty()).act(&state, &mut OwnEvents::default()));
    let (width, height) = (state.map().width(), state.map().height());
    assert_eq!(west.len(), 1);
    assert_eq!(
        east,
        west.iter()
            .map(|(kind, anchor)| (
                *kind,
                TilePos::new(width - 2 - anchor.x, height - 2 - anchor.y)
            ))
            .collect::<Vec<_>>()
    );
}

#[test]
fn scrapheap_still_techs() {
    let scrapheap = rung(BotDifficulty::Scrapheap);
    let scenario = arena(200);
    let mut state = scenario.build().unwrap();
    let mut opponent = seat_with(&scenario, 0, scrapheap);
    let mut events = OwnEvents::default();
    while state.current_tick() < 3_600 && foundries_of(&state, BuildingKind::Fabricator) == 0 {
        let commands = opponent.act(&state, &mut events);
        let ticked = state.tick(&commands);
        events.record(PlayerId(0), &state, &ticked.events);
    }
    assert_eq!(foundries_of(&state, BuildingKind::Fabricator), 1);
}

fn foundries_of(state: &State, kind: BuildingKind) -> usize {
    state
        .buildings()
        .iter()
        .filter(|building| building.player == PlayerId(0) && building.kind == kind)
        .count()
}

#[test]
fn targets_switch_only_for_a_clearly_better_investment() {
    let scenario = saturated(200);
    let model = map(&scenario);
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let frame = home_frame(&observation, &model);
    let candidate = |investment, score| Candidate {
        investment,
        score,
        next: investments::step(&observation, frame, investment),
    };
    let fabricator = Investment::Tech(BuildingKind::Fabricator);
    let mut memory = Memory::default();
    let mut saving = Saving::default();

    saving.settle(
        &observation,
        &[candidate(fabricator, 400)],
        500,
        0,
        &mut memory,
    );
    assert_eq!(saving.investment(), Some(fabricator));
    assert_eq!(saving.protected(), 100, "half the bank on adoption");

    let near = [
        candidate(Investment::Reclaimer, 549),
        candidate(fabricator, 400),
    ];
    saving.settle(&observation, &near, 500, 20, &mut memory);
    assert_eq!(saving.investment(), Some(fabricator), "a near tie holds");
    assert_eq!(saving.protected(), 110, "half of the earnings join it");

    let clear = [
        candidate(Investment::Reclaimer, 550),
        candidate(fabricator, 400),
    ];
    saving.settle(&observation, &clear, 500, 0, &mut memory);
    assert_eq!(saving.investment(), Some(Investment::Reclaimer));
    assert_eq!(saving.protected(), 110, "protected scrap carries over");

    saving.settle(
        &observation,
        &[candidate(fabricator, 100)],
        500,
        0,
        &mut memory,
    );
    assert_eq!(
        saving.investment(),
        None,
        "the reason is gone and nothing new is worth it"
    );
    assert_eq!(saving.protected(), 0);
}

#[test]
fn reclaimers_wait_for_home_scrap_to_run_down_and_refineries_need_a_fabricator() {
    let mut scenario = saturated(200);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Reclaimer,
        x: 8,
        y: 8,
    });
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let model = map(&scenario);
    let memory = Memory::default();
    let wants = |observation: &ObservationData, depletion: u32| {
        investments::candidates(&Situation {
            depletion,
            ..calm(observation, &model, &memory)
        })
        .into_iter()
        .map(|candidate| candidate.investment)
        .collect::<Vec<_>>()
    };
    assert!(
        !wants(&observation, 0).contains(&Investment::Reclaimer),
        "untouched home scrap still pays for workers"
    );
    let wanted = wants(&observation, 1);
    assert!(wanted.contains(&Investment::Reclaimer));
    let reclaimer = observation
        .my_buildings
        .iter()
        .find(|building| building.kind == BuildingKind::Reclaimer)
        .unwrap()
        .id;
    assert!(wanted.contains(&Investment::Upgrade {
        building: reclaimer,
        tier: 1
    }));
    assert_eq!(
        investments::step(
            &observation,
            home_frame(&observation, &model),
            Investment::Upgrade {
                building: reclaimer,
                tier: 1
            }
        ),
        Some((Step::Build(BuildingKind::Fabricator), 120))
    );
}

#[test]
fn reclaimers_and_refineries_wait_while_a_known_enemy_army_outweighs_the_seat_s() {
    // Home scrap running down wants a Reclaimer, and a Refinery for the one
    // built. A known enemy army that outweighs the seat's holds both back at
    // every rung, as it holds a Deep Bore back: what the seat would grow is
    // what an army it cannot meet takes from it.
    let mut scenario = saturated(200);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Reclaimer,
        x: 8,
        y: 8,
    });
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let model = map(&scenario);
    let reclaimer = observation
        .my_buildings
        .iter()
        .find(|building| building.kind == BuildingKind::Reclaimer)
        .unwrap()
        .id;
    let refinery = Investment::Upgrade {
        building: reclaimer,
        tier: 1,
    };
    let known = |lancers: u32| -> Memory {
        let units = remembered((0..lancers).map(|index| {
            let tile = TilePos::new(20, 1 + i32::try_from(index % 10).unwrap());
            (1_000 + index, UnitKind::Lancer, tile, 0)
        }));
        serde_json::from_value(serde_json::json!({
            "census": counted(&units),
            "units": units,
            "failures": [],
            "abandoned": [],
            "raided": [],
            "scouted": [],
            "stuck": [],
            "extractors": [],
        }))
        .unwrap()
    };
    for difficulty in BotDifficulty::ALL {
        let wants = |memory: &Memory| {
            investments::candidates(&Situation {
                depletion: 1,
                economy: crate::economy(difficulty),
                ..calm(&observation, &model, memory)
            })
            .into_iter()
            .map(|candidate| candidate.investment)
            .collect::<Vec<_>>()
        };
        let free = wants(&known(0));
        assert!(
            free.contains(&Investment::Reclaimer) && free.contains(&refinery),
            "{difficulty:?}: premise: nothing known"
        );
        let held = wants(&known(20));
        assert!(
            !held.contains(&Investment::Reclaimer) && !held.contains(&refinery),
            "{difficulty:?}: {held:?}"
        );
    }
}

#[test]
fn reclaimers_keep_coming_once_the_home_scrap_is_mined_out() {
    let mut scenario = saturated(200);
    for x in 6..12 {
        scenario.buildings.push(BuildingSpec {
            player: 0,
            kind: BuildingKind::Reclaimer,
            x,
            y: 8,
        });
    }
    let state = scenario.build().unwrap();
    let mut observation = ObservationData::fog_honest(&state, PlayerId(0));
    observation.tick = 2_400;
    let model = map(&scenario);
    let memory = Memory::default();
    let score = |depletion: u32| {
        investments::candidates(&Situation {
            depletion,
            ..calm(&observation, &model, &memory)
        })
        .into_iter()
        .find(|candidate| candidate.investment == Investment::Reclaimer)
        .map_or(0, |candidate| candidate.score)
    };
    assert!(
        score(0) < ADOPT,
        "six Reclaimers are plenty beside full nodes"
    );
    assert!(score(1_000) >= ADOPT, "but not once the nodes are gone");
}

/// The saturated arena with `scrap`, a West Crucible, West Lancers making up
/// its siege, and a West Kestrel in sight of East's army grown to outweigh
/// West's line, out of reach of West's buildings.
fn outlined(scrap: u32) -> Scenario {
    let mut scenario = saturated(scrap);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Crucible,
        x: 3,
        y: 8,
    });
    // West's line keeps just the Aggressive minimum army.
    scenario
        .units
        .retain(|unit| !(unit.player == 0 && unit.kind == UnitKind::Sentinel && unit.x >= 8));
    scenario.units.push(unit(0, UnitKind::Kestrel, 12, 6));
    for x in 3..=7 {
        scenario.units.push(unit(0, UnitKind::Lancer, x, 1));
    }
    for x in 15..=20 {
        for y in 3..=4 {
            scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
        }
    }
    scenario
}

fn crucible(state: &State) -> BuildingId {
    state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::Crucible)
        .unwrap()
        .id
}

#[test]
fn a_seat_saves_for_the_dear_unit_its_line_prefers_and_trains_it() {
    let scenario = outlined(UnitKind::Breaker.stats().cost - 100);
    let state = scenario.build().unwrap();
    let mut opponent = seat_with(&scenario, 0, thrifty());
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let trace = trace.unwrap();
    assert_eq!(
        trace.target.map(|target| target.investment),
        Some(Investment::Unit(UnitKind::Breaker)),
        "{trace:?}"
    );
    assert!(trace.protected > 0);
    assert!(
        !trains(&commands)
            .iter()
            .any(|(_, kind)| *kind == UnitKind::Breaker),
        "premise: not yet affordable"
    );
    assert!(
        !trains(&commands).iter().any(|(building, kind)| {
            *building == crucible(&state)
                || crate::composition::role(*kind) == Some(crate::composition::Role::Line)
        }),
        "the Crucible waits, and no cheaper line unit takes the scrap: {commands:?}"
    );
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    assert_eq!(
        json["saving"]["target"]["investment"],
        serde_json::json!({"unit": "breaker"})
    );
    let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
    let mut opponent = Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).unwrap();
    let richer = outlined(1_400);
    let mut state = richer.build().unwrap();
    let interval = crate::decision_interval(BotDifficulty::Standard);
    advance_to(&mut state, interval, &[]);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert!(
        trains(&commands).contains(&(crucible(&state), UnitKind::Breaker)),
        "{commands:?}"
    );
    assert_eq!(trace.unwrap().protected, 0, "the purchase spent it");
}

/// West's trace from the decision after it trained the Breaker it saved
/// for, with the purchase `accepted` into the Crucible's queue or cancelled
/// for a refund. Both runs bank 100, under the price of whatever the seat
/// saves for next, so what it protects outlasts the decision.
fn after_a_breaker_purchase(accepted: bool) -> Trace {
    let scenario = outlined(1_400);
    let mut state = scenario.build().unwrap();
    let crucible = crucible(&state);
    let anchor = state.building(crucible).unwrap().anchor;
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Train {
            building: crucible,
            kind: UnitKind::Breaker,
        },
    }]);
    if !accepted {
        state.tick(&[PlayerCommand {
            player: PlayerId(0),
            command: Command::CancelTrain {
                building: crucible,
                index: 0,
            },
        }]);
    }
    advance_to(
        &mut state,
        crate::decision_interval(BotDifficulty::Standard),
        &[],
    );
    let mut value = serde_json::to_value(&state).unwrap();
    value["players"][0]["scrap"] = 100.into();
    let state: State = serde_json::from_value(value).unwrap();
    let seat = seat_with(&scenario, 0, thrifty());
    let mut opponent = restored_with(&seat, &scenario, &state, |json| {
        json["saving"] = serde_json::json!({
            "protected": 0,
            "target": {
                "investment": {"unit": "breaker"},
                "attempt": {"step": {"train": "breaker"}, "anchor": anchor},
            },
        });
    });
    let (_, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    trace.unwrap()
}

#[test]
fn a_queued_unit_ends_its_saving_and_a_refunded_one_holds_the_bank_again() {
    let breaker = Some(Investment::Unit(UnitKind::Breaker));
    let trace = after_a_breaker_purchase(true);
    assert_ne!(trace.target.map(|t| t.investment), breaker, "{trace:?}");
    assert!(
        trace.protected < 100,
        "the next target's share grows from nothing: {trace:?}"
    );
    let trace = after_a_breaker_purchase(false);
    assert_eq!(trace.target.map(|t| t.investment), breaker, "{trace:?}");
    assert_eq!(trace.protected, 100, "the whole bank waits for the Breaker");
}

#[test]
fn a_producer_saved_for_queues_nothing_else_first() {
    // Line wanted against East's army out of reach of West's buildings, and
    // the Fabricator's Warden its dear unit.
    let mut scenario = saturated(200);
    scenario
        .units
        .retain(|unit| unit.kind != UnitKind::Sentinel || (unit.player == 0 && unit.x < 8));
    scenario.units.push(unit(0, UnitKind::Kestrel, 15, 4));
    scenario
        .units
        .extend((9..=13).map(|x| unit(0, UnitKind::Sentinel, x, 9)));
    for x in 17..=21 {
        for y in 1..=4 {
            scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
        }
    }
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Fabricator,
        x: 5,
        y: 7,
    });
    let state = scenario.build().unwrap();
    let fabricator = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::Fabricator)
        .unwrap()
        .id;
    let (commands, trace) =
        seat_with(&scenario, 0, thrifty()).act_traced(&state, &mut OwnEvents::default());
    let trace = trace.unwrap();
    assert_eq!(
        trace.target.map(|target| target.investment),
        Some(Investment::Unit(UnitKind::Warden)),
        "premise: {trace:?}"
    );
    assert!(
        !trains(&commands)
            .iter()
            .any(|(building, _)| *building == fabricator),
        "{commands:?}"
    );
}

#[test]
fn a_unit_saved_for_that_waits_on_busy_producers_wants_another() {
    let scenario = outlined(1_400);
    let mut state = scenario.build().unwrap();
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Train {
            building: crucible(&state),
            kind: UnitKind::Avalanche,
        },
    }]);
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let model = map(&scenario);
    let memory = Memory::default();
    let wants = |waiting: Option<BuildingKind>| {
        investments::candidates(&Situation {
            waiting,
            ..calm(&observation, &model, &memory)
        })
        .into_iter()
        .map(|candidate| candidate.investment)
        .collect::<Vec<_>>()
    };
    let another = Investment::Capacity(BuildingKind::Crucible);
    assert!(
        !wants(None).contains(&another),
        "premise: no role asks for it"
    );
    assert!(wants(Some(BuildingKind::Crucible)).contains(&another));
}

#[test]
fn opponents_invest_without_rejected_orders() {
    let mut scenario = Scenario::skirmish();
    for seat in &mut scenario.players {
        seat.bot = true;
        seat.bot_config = Some(config());
    }
    let mut state = scenario.build().unwrap();
    let mut seats = [seat(&scenario, 0), seat(&scenario, 1)];
    while state.current_tick() < 4_800 {
        let commands: Vec<_> = seats
            .iter_mut()
            .flat_map(|seat| seat.act(&state, &mut OwnEvents::default()))
            .collect();
        let report = state.tick(&commands);
        assert!(
            !report
                .events
                .iter()
                .any(|event| matches!(event, Event::CommandRejected { .. })),
            "{:?}",
            report.events
        );
    }
}

#[test]
fn a_restored_seat_continues_its_saving_exactly() {
    let mut scenario = Scenario::skirmish();
    for seat in &mut scenario.players {
        seat.bot = true;
        seat.bot_config = Some(config());
    }
    let mut state = scenario.build().unwrap();
    let mut seats = [seat(&scenario, 0), seat(&scenario, 1)];
    let mut protected = false;
    while state.current_tick() < 1_500 {
        let commands: Vec<_> = seats
            .iter_mut()
            .flat_map(|seat| seat.act(&state, &mut OwnEvents::default()))
            .collect();
        state.tick(&commands);
        protected |= seats.iter().any(|seat| seat.protected_scrap() > 0);
    }
    assert!(protected, "premise: the run saved for something");
    let mut restored: Vec<Opponent> = seats
        .iter()
        .map(|seat| {
            let json = serde_json::to_string(&seat.checkpoint()).unwrap();
            let checkpoint: Checkpoint = serde_json::from_str(&json).unwrap();
            Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).unwrap()
        })
        .collect();
    for _ in 0..600 {
        let original: Vec<_> = seats
            .iter_mut()
            .flat_map(|seat| seat.act(&state, &mut OwnEvents::default()))
            .collect();
        let resumed: Vec<_> = restored
            .iter_mut()
            .flat_map(|seat| seat.act(&state, &mut OwnEvents::default()))
            .collect();
        assert_eq!(original, resumed);
        state.tick(&original);
    }
}

#[test]
fn a_scaffold_stays_pending_until_its_ground_is_confirmed() {
    let scenario = saturated(400);
    let model = map(&scenario);
    let state = scenario.build().unwrap();
    let mut observation = ObservationData::fog_honest(&state, PlayerId(0));
    let fabricator = Investment::Tech(BuildingKind::Fabricator);
    let candidates = [Candidate {
        investment: fabricator,
        score: 400,
        next: investments::step(&observation, home_frame(&observation, &model), fabricator),
    }];
    let mut memory = Memory::default();
    let mut saving = Saving::default();
    saving.settle(&observation, &candidates, 500, 0, &mut memory);
    let anchor = TilePos::new(9, 8);
    saving.attempted(Step::Build(BuildingKind::Fabricator), anchor);

    let mut scaffold = observation.my_buildings[0].clone();
    scaffold.id = BuildingId(99);
    scaffold.kind = BuildingKind::Fabricator;
    scaffold.anchor = anchor;
    scaffold.built = false;
    scaffold.provisional = true;
    observation.my_buildings.push(scaffold);
    observation.tick = 12;
    saving.settle(&observation, &candidates, 500, 0, &mut memory);
    assert!(saving.pending(), "a scaffold is not yet a site");
    assert_eq!(saving.investment(), Some(fabricator));

    observation.my_buildings.pop();
    observation.tick = 24;
    saving.settle(&observation, &candidates, 500, 0, &mut memory);
    assert!(!saving.pending());
    assert!(
        memory.failed(BuildingKind::Fabricator, anchor, 24),
        "revealed and refunded"
    );
    assert_eq!(saving.investment(), Some(fabricator), "the target stays");
}

#[test]
fn a_harvester_sealed_off_from_the_site_never_builds_it() {
    let mut scenario = arena(400);
    scenario.map[7].replace_range(5..8, "###");
    scenario.map[8].replace_range(5..8, "#.#");
    scenario.map[9].replace_range(5..8, "###");
    let sealed = harvester(0, 6, 8);
    scenario.units = vec![
        sealed,
        harvester(0, 12, 3),
        harvester(0, 13, 3),
        harvester(0, 12, 4),
        harvester(1, 16, 5),
        harvester(1, 17, 5),
    ];
    let state = scenario.build().unwrap();
    let sealed = state
        .units()
        .iter()
        .find(|unit| unit.tile() == TilePos::new(sealed.x, sealed.y))
        .unwrap()
        .id;
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    let (builders, anchor) = commands
        .iter()
        .find_map(|command| match &command.command {
            Command::Build { units, anchor, .. } => Some((units.clone(), *anchor)),
            _ => None,
        })
        .expect("the target is bought");
    let nearest = |unit: &aftermine_sim::state::Unit| unit.tile().chebyshev(anchor);
    let sealed_distance = nearest(state.unit(sealed).unwrap());
    assert!(
        state
            .units()
            .iter()
            .filter(|unit| unit.player == PlayerId(0) && unit.id != sealed)
            .all(|unit| nearest(unit) > sealed_distance),
        "premise: the sealed Harvester is nearest the site"
    );
    assert!(!builders.contains(&sealed));
}

#[test]
fn mirrored_seats_rank_equal_extractor_frames_alike() {
    let mut scenario = Scenario::skirmish();
    for seat in &mut scenario.players {
        seat.bot = true;
        seat.bot_config = Some(config());
    }
    let state = scenario.build().unwrap();
    let model = map(&scenario);
    let memory = Memory::default();
    let first_extractor = |player: u8| {
        let observation = ObservationData::fog_honest(&state, PlayerId(player));
        investments::candidates(&Situation {
            ..calm(&observation, &model, &memory)
        })
        .into_iter()
        .find_map(|candidate| match candidate.investment {
            Investment::Extractor(frame) => Some(frame),
            _ => None,
        })
        .expect("a frame is in reach")
    };
    let (width, height) = (state.map().width(), state.map().height());
    let west = first_extractor(0);
    assert_eq!(
        first_extractor(1),
        TilePos::new(width - 2 - west.x, height - 2 - west.y)
    );
}

#[test]
fn a_building_with_nowhere_to_stand_is_not_saved_for() {
    for bank in [130, 100] {
        let (commands, trace, foundry) = nowhere_to_stand(bank);
        assert!(builds(&commands).is_empty(), "premise: no spot can take it");
        assert!(
            !matches!(
                trace.target.map(|target| target.investment),
                Some(Investment::Tech(_) | Investment::Capacity(_) | Investment::Reclaimer)
            ),
            "bank {bank}: {trace:?}"
        );
        assert!(
            trains(&commands)
                .iter()
                .any(|(building, _)| *building == foundry),
            "production goes on: {commands:?}"
        );
    }
}

/// The first decision of a saturated seat with `bank` scrap whose every home
/// spot is taken.
fn nowhere_to_stand(bank: u32) -> (Vec<PlayerCommand>, Trace, BuildingId) {
    let mut scenario = saturated(bank);
    let model = map(&scenario);
    let start = model.start(PlayerId(0)).unwrap();
    fill(&mut scenario, &model, &[start], |_| true);
    let state = scenario.build().unwrap();
    let (commands, trace) =
        seat_with(&scenario, 0, thrifty()).act_traced(&state, &mut OwnEvents::default());
    (commands, trace.unwrap(), foundries(&state, PlayerId(0))[0])
}

/// Stands a Turret on every spot beside `foundries` that `keep` keeps, for
/// two-by-two buildings and smaller ones alike.
fn fill(
    scenario: &mut Scenario,
    model: &MapModel,
    foundries: &[TilePos],
    keep: impl Fn(TilePos) -> bool,
) {
    let spots: Vec<TilePos> = [BuildingKind::Fabricator, BuildingKind::Reclaimer]
        .into_iter()
        .flat_map(|kind| model.spots(PlayerId(0), foundries.to_vec(), kind))
        .filter(|anchor| keep(*anchor))
        .collect();
    for anchor in spots {
        if occupied(scenario, anchor) {
            continue;
        }
        scenario.buildings.push(BuildingSpec {
            player: 0,
            kind: BuildingKind::Turret,
            x: anchor.x,
            y: anchor.y,
        });
    }
}

/// Whether a unit or building of `scenario` stands on `tile`.
fn occupied(scenario: &Scenario, tile: TilePos) -> bool {
    let state = scenario.build().unwrap();
    scenario
        .units
        .iter()
        .any(|unit| TilePos::new(unit.x, unit.y) == tile)
        || state.buildings().iter().any(|building| {
            let (width, height) = building.kind.size();
            (building.anchor.x..building.anchor.x + width).contains(&tile.x)
                && (building.anchor.y..building.anchor.y + height).contains(&tile.y)
        })
}

#[test]
fn a_seat_whose_home_is_full_builds_beside_its_other_foundry() {
    let mut scenario = saturated(400);
    let expansion = TilePos::new(10, 8);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Foundry,
        x: expansion.x,
        y: expansion.y,
    });
    let model = map(&scenario);
    let start = model.start(PlayerId(0)).unwrap();
    let distance = |a: TilePos, b: TilePos| (a.x - b.x).abs().max((a.y - b.y).abs());
    fill(&mut scenario, &model, &[start, expansion], |anchor| {
        distance(anchor, start) < distance(anchor, expansion)
    });
    let state = scenario.build().unwrap();
    let (commands, trace) =
        seat_with(&scenario, 0, thrifty()).act_traced(&state, &mut OwnEvents::default());
    let homes: Vec<(BuildingKind, TilePos)> = builds(&commands)
        .into_iter()
        .filter(|(kind, _)| {
            matches!(
                kind,
                BuildingKind::Fabricator
                    | BuildingKind::Airworks
                    | BuildingKind::Crucible
                    | BuildingKind::Reclaimer
            )
        })
        .collect();
    assert!(!homes.is_empty(), "{trace:?}");
    // The nearest blocks an expansion Foundry leaves room for.
    let beside = model
        .spots(PlayerId(0), vec![expansion], BuildingKind::Fabricator)
        .map(|anchor| distance(anchor, expansion))
        .next()
        .unwrap();
    for (kind, anchor) in homes {
        assert!(
            distance(anchor, expansion) <= beside + 1,
            "{kind:?} at {anchor:?}"
        );
        assert!(
            distance(anchor, start) > distance(anchor, expansion),
            "{kind:?} at {anchor:?}"
        );
    }
}

#[test]
fn no_building_goes_beside_a_foundry_no_worker_can_reach() {
    // Rock splits the field; West owns a Foundry across it, where only
    // East's workers stand.
    let mut scenario = arena(400);
    scenario.map = [
        "########################################",
        "#..................##..................#",
        "#..................##..................#",
        "#..................##..................#",
        "#..................##..................#",
        "#..1...............##...............2..#",
        "#..................##..................#",
        "#..................##..................#",
        "#..................##..................#",
        "#..................##..................#",
        "#..................##..................#",
        "########################################",
    ]
    .map(str::to_owned)
    .to_vec();
    scenario.units.clear();
    scenario.units.extend((1..=10).map(|y| harvester(0, 1, y)));
    scenario.units.extend((1..=10).map(|y| harvester(1, 38, y)));
    let across = TilePos::new(26, 5);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Foundry,
        x: across.x,
        y: across.y,
    });
    let state = scenario.build().unwrap();
    let model = map(&scenario);
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let home = model.component(model.start(PlayerId(0)).unwrap());
    assert_ne!(model.component(across), home, "premise: across the rock");
    let spots: Vec<TilePos> = investments::anchors(
        &model,
        &observation,
        Investment::Tech(BuildingKind::Fabricator),
        BuildingKind::Fabricator,
    )
    .collect();
    assert!(!spots.is_empty());
    assert!(
        spots.iter().all(|spot| model.component(*spot) == home),
        "{:?}",
        spots.iter().find(|spot| model.component(**spot) != home)
    );
}

#[test]
fn checkpoints_reject_state_off_the_map_and_survive_extreme_samples() {
    let scenario = saturated(400);
    let state = scenario.build().unwrap();
    let json = serde_json::to_value(seat_with(&scenario, 0, thrifty()).checkpoint()).unwrap();
    let restore = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut json = json.clone();
        edit(&mut json);
        let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
        Opponent::restore(&checkpoint, &scenario, &state, map(&scenario))
    };
    assert_eq!(
        restore(&|json| {
            json["memory"]["units"] = serde_json::json!([
                {"id": 1, "kind": "sentinel", "tile": {"x": i32::MIN, "y": 0}, "seen": 0}
            ]);
            json["memory"]["census"] = counted(&json["memory"]["units"]);
        })
        .err()
        .unwrap(),
        "checkpoint enemy units are off the map"
    );
    assert_eq!(
        restore(&|json| {
            json["saving"]["target"] =
                serde_json::json!({"investment": {"extractor": {"x": 999, "y": 0}}, "attempt": null});
        })
        .err()
        .unwrap(),
        "checkpoint saving target is off the map"
    );
    assert_eq!(
        restore(&|json| json["missions"]["next"] = 1_000_000.into())
            .err()
            .unwrap(),
        "checkpoint mission ids are out of order"
    );
    let mut opponent = restore(&|json| {
        json["income"]["previous"] =
            serde_json::json!({"tick": 0, "bank": u32::MAX, "spent": u32::MAX});
    })
    .unwrap();
    let mut state = state.clone();
    advance_to(&mut state, 12, &[]);
    opponent.act(&state, &mut OwnEvents::default());
}

#[test]
fn drones_out_of_a_bay_move_neither_the_threat_nor_the_army_behind_the_share() {
    let mut scenario = saturated(0);
    scenario.units.push(aftermine_sim::scenario::UnitSpec {
        player: 0,
        kind: UnitKind::Roc,
        x: 8,
        y: 8,
    });
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let roc = observation
        .my_units
        .iter()
        .find(|unit| unit.kind == UnitKind::Roc)
        .unwrap()
        .clone();
    let profile = ResolvedProfile::resolve(BotConfig::new(
        BotDifficulty::Standard,
        BotStance::Balanced,
        1,
    ));
    let mut next = 10_000;
    let mut unit = |kind, player, host| {
        next += 1;
        aftermine_sim::observation::UnitObs {
            id: UnitId(next),
            kind,
            player,
            host,
            ..roc.clone()
        }
    };
    let enemy_host = UnitId(9_999);
    let own: Vec<_> = (0..6)
        .map(|_| unit(UnitKind::Drone, PlayerId(0), Some(roc.id)))
        .collect();
    let hostile: Vec<_> = (0..6)
        .map(|_| unit(UnitKind::Drone, PlayerId(1), Some(enemy_host)))
        .collect();
    // Sentinels near the base in steps finer than the drones' worth, so
    // the threat crosses every point where the share changes.
    for sentinels in 0..80 {
        let mut docked = observation.clone();
        docked.enemy_units = (0..sentinels)
            .map(|_| unit(UnitKind::Sentinel, PlayerId(1), None))
            .collect();
        let mut launched = docked.clone();
        launched.my_units.extend(own.iter().cloned());
        launched.enemy_units.extend(hostile.iter().cloned());
        assert_eq!(
            crate::decision::share(&launched, &profile),
            crate::decision::share(&docked, &profile),
            "{sentinels} sentinels"
        );
    }
}

#[test]
fn enemies_near_the_base_lower_the_share_by_what_they_trade_against_the_army() {
    // Two Lancers near the base. Four Sentinels, worth more but beaten by
    // them, hold no more of the share than no army at all; two Wardens,
    // which beat them, keep it whole.
    let mut scenario = saturated(0);
    scenario.units.push(aftermine_sim::scenario::UnitSpec {
        player: 0,
        kind: UnitKind::Sentinel,
        x: 8,
        y: 8,
    });
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let template = observation
        .my_units
        .iter()
        .find(|unit| unit.kind == UnitKind::Sentinel)
        .unwrap()
        .clone();
    let profile = ResolvedProfile::resolve(BotConfig::new(
        BotDifficulty::Standard,
        BotStance::Balanced,
        1,
    ));
    let units = |kind: UnitKind, player: PlayerId, count: u32, first: u32| {
        (0..count)
            .map(|index| aftermine_sim::observation::UnitObs {
                id: UnitId(first + index),
                kind,
                player,
                ..template.clone()
            })
            .collect::<Vec<_>>()
    };
    let share = |army: Option<(UnitKind, u32)>, lancers: u32| {
        let mut seen = observation.clone();
        seen.my_units
            .retain(|unit| unit.kind.stats().weapons.is_empty());
        if let Some((kind, count)) = army {
            seen.my_units
                .extend(units(kind, PlayerId(0), count, 10_000));
        }
        seen.enemy_units = units(UnitKind::Lancer, PlayerId(1), lancers, 20_000);
        crate::decision::share(&seen, &profile)
    };
    let calm = share(None, 0);
    let bare = share(None, 2);
    assert!(
        bare < calm,
        "premise: Lancers with no army to meet them cut the share"
    );
    assert!(
        4 * UnitKind::Sentinel.stats().cost > 2 * UnitKind::Lancer.stats().cost,
        "premise: the Sentinels are worth more"
    );
    assert_eq!(share(Some((UnitKind::Sentinel, 4)), 2), bare);
    assert_eq!(share(Some((UnitKind::Warden, 2)), 2), calm);
}

#[test]
fn a_seat_saving_for_tech_turns_to_a_free_extractor_frame_at_every_rung() {
    // A free frame beside West's Foundry pays for itself within a minute,
    // which no tech building does.
    let mut scenario = saturated(0);
    scenario.map[1].replace_range(6..7, "E");
    let frame = TilePos::new(6, 1);
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let model = map(&scenario);
    let memory = Memory::default();
    let fabricator = Investment::Tech(BuildingKind::Fabricator);
    for difficulty in [
        BotDifficulty::Scrapheap,
        BotDifficulty::Standard,
        BotDifficulty::Veteran,
        BotDifficulty::Prime,
    ] {
        let candidates = investments::candidates(&Situation {
            economy: crate::economy(difficulty),
            plans_bores: crate::plans_deep_bores(difficulty),
            ..calm(&observation, &model, &memory)
        });
        let mut saving = Saving::default();
        let mut scratch = Memory::default();
        let tech: Vec<Candidate> = candidates
            .iter()
            .copied()
            .filter(|candidate| candidate.investment == fabricator)
            .collect();
        saving.settle(&observation, &tech, 500, 0, &mut scratch);
        assert_eq!(saving.investment(), Some(fabricator), "premise");
        saving.settle(&observation, &candidates, 500, 0, &mut scratch);
        assert_eq!(
            saving.investment(),
            Some(Investment::Extractor(frame)),
            "{difficulty:?}"
        );
    }
}

#[test]
fn a_shooter_remembered_out_of_sight_still_counts_against_a_site() {
    // An East Lancer seen beside a Turret site has stepped out of sight. Its
    // fire still counts, by how sure the seat is it is still there: a gun that
    // outranges what it hits shoots from the fog.
    let anchor = TilePos::new(10, 3);
    let built = |lancer: bool| {
        let mut scenario = arena(400);
        scenario.units.push(unit(0, UnitKind::Harvester, 9, 2));
        if lancer {
            scenario.units.push(unit(1, UnitKind::Lancer, 14, 3));
        }
        let state = scenario.build().unwrap();
        (scenario, state)
    };
    let (_, seen) = built(true);
    let mut memory = Memory::default();
    memory.observe_stranded(&ObservationData::fog_honest(&seen, PlayerId(0)), |_| false);
    let (scenario, gone) = built(false);
    let observation = ObservationData::fog_honest(&gone, PlayerId(0));
    let builder = observation
        .my_units
        .iter()
        .find(|unit| unit.tile == TilePos::new(9, 2))
        .unwrap();
    let map = map(&scenario);
    let stands = |memory: &Memory| {
        crate::placement::stands(
            &observation,
            &map,
            memory,
            crate::placement::Raising::fresh(BuildingKind::Turret, anchor),
            &[],
            &[builder],
        )
    };
    assert!(stands(&Memory::default()), "premise: nothing in sight");
    assert!(
        !stands(&memory),
        "the remembered Lancer kills the builder first"
    );
}

#[test]
fn a_crew_the_fire_would_kill_before_it_paid_leaves_its_site() {
    // An East Sentinel comes on a West Harvester raising a Turret site. The
    // site would stand, but the builder would not pay its way under that
    // fire: it runs back beside the Foundry rather than build until it falls.
    let site = TilePos::new(10, 3);
    let mut scenario = arena(400);
    scenario.units.push(unit(1, UnitKind::Sentinel, 16, 3));
    let mut state = scenario.build().unwrap();
    let builder = at(&state, 7, 6);
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Build {
            units: vec![builder],
            kind: BuildingKind::Turret,
            anchor: site,
            queue: false,
            defer: false,
        },
    }]);
    let building = |state: &State| {
        state.unit(builder).is_some_and(|unit| {
            ObservationData::fog_honest(state, PlayerId(0))
                .my_units
                .iter()
                .any(|own| own.id == unit.id && own.site.is_some())
        })
    };
    while !building(&state) && state.current_tick() < 600 {
        state.tick(&[]);
    }
    assert!(building(&state), "premise: the builder reached its site");
    let raider = at(&state, 16, 3);
    let next = state.current_tick().next_multiple_of(12);
    advance_to(
        &mut state,
        next,
        &[PlayerCommand {
            player: PlayerId(1),
            command: Command::Run {
                units: vec![raider],
                goal: TilePos::new(13, 3),
                queue: false,
            },
        }],
    );
    while ObservationData::fog_honest(&state, PlayerId(0))
        .enemy_units
        .is_empty()
        && state.current_tick() < 1_200
    {
        let next = (state.current_tick() + 1).next_multiple_of(12);
        advance_to(&mut state, next, &[]);
    }
    assert!(state.unit(builder).is_some(), "premise: the builder stands");
    let mut opponent = seat_with(&scenario, 0, thrifty());
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let foundry = state
        .buildings()
        .iter()
        .find(|building| building.player == PlayerId(0) && building.kind == BuildingKind::Foundry)
        .unwrap();
    let beside: Vec<TilePos> =
        crate::frame::ring(foundry.anchor, BuildingKind::Foundry.size()).collect();
    assert!(
        runs(&commands)
            .iter()
            .any(|(units, goal)| units.contains(&builder) && beside.contains(goal)),
        "{commands:?}"
    );
    // While that fire stands, nobody is sent back to the site.
    state.tick(&commands);
    let next = state.current_tick().next_multiple_of(12);
    advance_to(&mut state, next, &[]);
    let later = opponent.act(&state, &mut OwnEvents::default());
    assert!(
        builds(&later).iter().all(|(_, anchor)| *anchor != site),
        "{later:?}"
    );
}

#[test]
fn a_welder_the_fire_would_kill_before_it_paid_leaves_the_building() {
    // A West Harvester welds a Fabricator on order while an East Lancer
    // shoots it. One of its shots kills the welder, so the weld would not pay
    // its way under that fire: the welder runs back beside the Foundry rather
    // than weld until it falls.
    let mut scenario = arena(400);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Fabricator,
        x: 10,
        y: 2,
    });
    scenario.units.push(unit(1, UnitKind::Lancer, 14, 3));
    let mut state = scenario.build().unwrap();
    let welder = at(&state, 7, 6);
    let fabricator = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::Fabricator)
        .unwrap()
        .id;
    let raider = at(&state, 14, 3);
    state.tick(&[PlayerCommand {
        player: PlayerId(1),
        command: Command::Attack {
            units: vec![raider],
            target: AttackTarget::Building(fabricator),
            queue: false,
        },
    }]);
    let damaged = |state: &State| {
        state.buildings().iter().any(|building| {
            building.id == fabricator && building.hp < building.kind.base_stats().max_hp
        })
    };
    while !damaged(&state) && state.current_tick() < 600 {
        state.tick(&[]);
    }
    assert!(damaged(&state), "premise: the Lancer hits the Fabricator");
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Repair {
            units: vec![welder],
            building: fabricator,
            queue: false,
        },
    }]);
    let welding = |state: &State| {
        ObservationData::fog_honest(state, PlayerId(0))
            .my_units
            .iter()
            .any(|unit| {
                unit.id == welder
                    && unit.repair == Some(aftermine_sim::observation::RepairWork::Ordered)
                    && unit.tile.chebyshev(TilePos::new(10, 2)) <= 3
            })
    };
    while !welding(&state) && state.current_tick() < 1_200 {
        state.tick(&[]);
    }
    assert!(welding(&state), "premise: the welder is at it under fire");
    let next = state.current_tick().next_multiple_of(12);
    advance_to(&mut state, next, &[]);
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        runs(&commands)
            .iter()
            .any(|(units, _)| units.contains(&welder)),
        "{commands:?}"
    );
}

#[test]
fn a_welder_with_no_refuge_out_of_the_fire_keeps_welding() {
    // East Lancers shell West's Foundry and cover every tile beside it. A
    // welder at it would not pay its way, but with nowhere out of the fire to
    // go it keeps welding; given a second Foundry out of reach, it goes there.
    let welded = |refuge: bool| {
        let mut scenario = field();
        scenario.players[0].scrap = 400;
        if refuge {
            scenario.buildings.push(BuildingSpec {
                player: 0,
                kind: BuildingKind::Foundry,
                x: 20,
                y: 20,
            });
        }
        scenario.units.extend([
            unit(0, UnitKind::Harvester, 5, 13),
            unit(1, UnitKind::Lancer, 8, 11),
            unit(1, UnitKind::Lancer, 8, 12),
        ]);
        let mut state = scenario.build().unwrap();
        let home = state
            .buildings()
            .iter()
            .find(|building| {
                building.player == PlayerId(0)
                    && building.kind == BuildingKind::Foundry
                    && building.anchor != TilePos::new(20, 20)
            })
            .unwrap()
            .id;
        let welder = at(&state, 5, 13);
        let lancers = vec![at(&state, 8, 11), at(&state, 8, 12)];
        state.tick(&[PlayerCommand {
            player: PlayerId(1),
            command: Command::Attack {
                units: lancers,
                target: AttackTarget::Building(home),
                queue: false,
            },
        }]);
        let whole = |state: &State| {
            state.buildings().iter().any(|building| {
                building.id == home && building.hp == building.kind.base_stats().max_hp
            })
        };
        while whole(&state) && state.current_tick() < 600 {
            state.tick(&[]);
        }
        state.tick(&[PlayerCommand {
            player: PlayerId(0),
            command: Command::Repair {
                units: vec![welder],
                building: home,
                queue: false,
            },
        }]);
        let next = (state.current_tick() + 24).next_multiple_of(12);
        advance_to(&mut state, next, &[]);
        assert!(
            ObservationData::fog_honest(&state, PlayerId(0))
                .my_units
                .iter()
                .any(|unit| unit.id == welder
                    && unit.repair == Some(aftermine_sim::observation::RepairWork::Ordered)),
            "premise: the welder is at it"
        );
        let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
        runs(&commands)
            .iter()
            .any(|(units, _)| units.contains(&welder))
    };
    assert!(welded(true), "premise: out of the fire, it would go");
    assert!(!welded(false), "nowhere to go: it keeps welding");
}

#[test]
fn a_cradle_whose_crew_is_pulled_gets_no_new_crew_that_decision() {
    // A Lancer's fire would kill a Maw cradle's founder before the work it
    // has left paid it back, so the founder runs. The others it would have
    // been joined by are not sent in its place: counted beside a founder who
    // is leaving, they would go into the same fire.
    let anchor = TilePos::new(6, 13);
    let mut scenario = field();
    scenario.map[4].replace_range(8..9, "E");
    scenario.players[0].scrap = UnitKind::Maw.stats().cost + 400;
    scenario
        .units
        .extend((1..5).map(|x| unit(0, UnitKind::Excavator, x, 21)));
    scenario.units.extend([
        unit(0, UnitKind::Excavator, 5, 17),
        unit(0, UnitKind::Kestrel, 11, 10),
        unit(1, UnitKind::Lancer, 12, 13),
    ]);
    scenario.buildings.extend([
        building(0, BuildingKind::Crucible, 3, 16),
        building(0, BuildingKind::Extractor, 8, 4),
    ]);
    let mut state = bored(&scenario);
    let founder = at(&state, 5, 17);
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Build {
            units: vec![founder],
            kind: BuildingKind::MawCradle,
            anchor,
            queue: false,
            defer: false,
        },
    }]);
    let next = state.current_tick().next_multiple_of(12);
    advance_to(&mut state, next, &[]);
    let cradle = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::MawCradle)
        .expect("premise: the cradle is placed")
        .id;
    let stats = BuildingKind::MawCradle.base_stats();
    let state = raised(
        &state,
        cradle,
        stats.max_hp - 200,
        stats.construction.build_ticks - 200,
    );
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        runs(&commands)
            .iter()
            .any(|(units, _)| units.contains(&founder)),
        "{commands:?}"
    );
    assert!(
        builds(&commands)
            .iter()
            .all(|(kind, _)| *kind != BuildingKind::MawCradle),
        "{commands:?}"
    );
}

#[test]
fn a_shooter_that_cannot_leave_its_ground_counts_in_full_while_remembered() {
    // An East Lancer across a pit from a Turret site, on ground it cannot
    // leave without a carrier, steps out of sight. Long after a shooter that
    // could walk off would have faded, the seat still remembers it there,
    // and its fire still counts in full against the site's builder.
    let anchor = TilePos::new(10, 3);
    let built = |lancer: bool| {
        let mut scenario = arena(400);
        for row in &mut scenario.map[1..11] {
            row.replace_range(12..13, "~");
        }
        scenario.units.push(unit(0, UnitKind::Harvester, 9, 2));
        if lancer {
            scenario.units.push(unit(1, UnitKind::Lancer, 14, 3));
        }
        let state = scenario.build().unwrap();
        (scenario, state)
    };
    let (scenario, seen) = built(true);
    let map = map(&scenario);
    let home = map
        .start(PlayerId(0))
        .and_then(|start| map.component(start));
    let mut memory = Memory::default();
    memory.observe_stranded(&ObservationData::fog_honest(&seen, PlayerId(0)), |unit| {
        crate::missions::stranded(unit, &map, home)
    });
    assert!(
        memory
            .units()
            .iter()
            .any(|unit| crate::missions::stranded(unit, &map, home)),
        "premise: the Lancer is seen, on ground it cannot leave"
    );
    let (_, mut gone) = built(false);
    let builder = at(&gone, 9, 2);
    while memory
        .units()
        .iter()
        .any(|unit| unit.confidence(gone.current_tick()) > 0)
    {
        gone.tick(&[]);
    }
    let observation = ObservationData::fog_honest(&gone, PlayerId(0));
    let builder = observation
        .my_units
        .iter()
        .find(|unit| unit.id == builder)
        .unwrap();
    let stands = |memory: &Memory| {
        crate::placement::stands(
            &observation,
            &map,
            memory,
            crate::placement::Raising::fresh(BuildingKind::Turret, anchor),
            &[],
            &[builder],
        )
    };
    assert!(stands(&Memory::default()), "premise: nothing in sight");
    assert!(
        !stands(&memory),
        "the stranded Lancer still kills the builder first"
    );
}

#[test]
fn a_site_goes_up_only_where_it_outlasts_a_moving_raider_s_next_step() {
    // A Flak Turret's builder just past a Buzzard's reach stands while the
    // Buzzard stays put, so keeping the site judges it there. One seen
    // moving could cover that tile before the seat looks again and pull the
    // builder, so a site goes up only where it outlasts that step; and none
    // goes where fire nobody sees has lately landed.
    let anchor = TilePos::new(10, 7);
    let mut scenario = arena(400);
    scenario.units.extend([
        unit(0, UnitKind::Harvester, 11, 8),
        unit(1, UnitKind::Buzzard, 10, 2),
    ]);
    let state = scenario.build().unwrap();
    let mut observation =
        aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0));
    let buzzard = observation
        .enemy_units
        .iter()
        .find(|enemy| enemy.kind == UnitKind::Buzzard)
        .expect("premise: the Buzzard is in sight")
        .id;
    let map = map(&scenario);
    let memory = crate::memory::Memory::default();
    let site = crate::placement::Raising::fresh(BuildingKind::FlakTurret, anchor);
    let rises = |observation: &aftermine_sim::observation::ObservationData, moving: &[UnitId]| {
        let builder = observation
            .my_units
            .iter()
            .find(|unit| unit.kind == UnitKind::Harvester)
            .unwrap();
        crate::placement::rises((observation, &map, &memory), site, &[builder], (12, moving))
    };
    assert!(
        rises(&observation, &[]),
        "premise: past its reach as it stands"
    );
    assert!(
        !rises(&observation, &[buzzard]),
        "not past a moving one's step"
    );
    observation
        .fog_shots
        .push(aftermine_sim::observation::ShotMark {
            entry: TilePos::new(12, 7),
            impact: TilePos::new(11, 7),
            from: chassis::compass::CompassPoint::try_from(0).unwrap(),
            shooter: aftermine_sim::vision::Shooter::Unit(UnitKind::Lancer),
            at: 0,
        });
    assert!(!rises(&observation, &[]), "nor beside fire nobody sees");
}
