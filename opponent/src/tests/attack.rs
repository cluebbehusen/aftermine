use super::*;

/// West army spots near home.
pub(super) const WEST: [(i32, i32); 8] = [
    (6, 9),
    (7, 9),
    (8, 9),
    (9, 9),
    (6, 10),
    (7, 10),
    (8, 10),
    (9, 10),
];

/// The field with West's garrison, `west` West Sentinels and the given East
/// units.
pub(super) fn armed(west: usize, east: &[(UnitKind, i32, i32)]) -> Scenario {
    armed_as(UnitKind::Sentinel, west, east)
}

/// [`armed`] with West's army of `kind`; its garrison stays Sentinels.
pub(super) fn armed_as(kind: UnitKind, west: usize, east: &[(UnitKind, i32, i32)]) -> Scenario {
    let mut scenario = field();
    for (x, y) in GARRISON {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    for (x, y) in &WEST[..west] {
        scenario.units.push(unit(0, kind, *x, *y));
    }
    for (kind, x, y) in east {
        scenario.units.push(unit(1, *kind, *x, *y));
    }
    scenario
}

fn east_start() -> MissionKind {
    MissionKind::Attack {
        owner: PlayerId(1),
        building: BuildingKind::Foundry,
        anchor: TilePos::new(43, 11),
    }
}

pub(super) fn attack(missions: &[MissionStatus]) -> Option<MissionStatus> {
    missions
        .iter()
        .copied()
        .find(|mission| matches!(mission.kind, MissionKind::Attack { .. }))
}

/// Attack phases in the order the traces show them.
pub(super) fn phases(traces: &[Trace]) -> Vec<Phase> {
    let mut seen = Vec::new();
    for trace in traces {
        if let Some(mission) = attack(&trace.missions)
            && seen.last() != Some(&mission.phase)
        {
            seen.push(mission.phase);
        }
    }
    seen
}

#[test]
fn an_opportunity_above_the_stance_minimum_launches() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let mission = attack(&trace.unwrap().missions).expect("an attack forms");
    assert_eq!(mission.kind, east_start(), "no enemy building is known yet");
    assert_eq!(mission.phase, Phase::Gather);
    let sent = hunts(&commands);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, mission.goal, "the army gathers at its rally");
    assert_eq!(sent[0].0.len(), mission.units as usize);
    assert_eq!(
        sent[0].0.len(),
        WEST.len(),
        "the whole free army beyond the garrison goes"
    );
}

#[test]
fn a_launch_reports_what_the_seat_believed_until_the_next_decision() {
    let scenario = armed(8, &[]);
    let mut state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let mission = attack(&trace.unwrap().missions).expect("an attack forms");
    let [launch] = opponent.launches() else {
        panic!("{:?}", opponent.launches());
    };
    assert_eq!(launch.mission, mission.id);
    assert_eq!(launch.kind, mission.kind);
    assert_eq!(launch.defense, 0, "no enemy building is known yet");
    assert!(launch.need > 0 && launch.margin > 0);
    assert!(
        launch.sent >= launch.need,
        "an attack launches only once it can beat its need"
    );
    let mut sent = hunts(&commands)[0].0.clone();
    sent.sort_unstable();
    assert_eq!(launch.units, sent);

    let checkpoint = serde_json::to_string(&opponent.checkpoint()).unwrap();
    assert!(!checkpoint.contains("launch"), "never saved");
    state.tick(&commands);
    advance_to(&mut state, 12, &[]);
    opponent.act(&state, &mut OwnEvents::default());
    assert!(opponent.launches().is_empty(), "{:?}", opponent.launches());
}

#[test]
fn an_army_below_the_stance_minimum_stays_home() {
    // The most Sentinels beyond the garrison that stay under the minimum.
    let cost = u64::from(UnitKind::Sentinel.stats().cost);
    let under = (crate::missions::minimum(BotStance::Balanced) - 1) / cost;
    let scenario = armed(usize::try_from(under).unwrap(), &[]);
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert!(hunts(&commands).is_empty());
    assert!(trace.unwrap().missions.is_empty());
}

#[test]
fn known_defenses_hold_an_attack_until_waiting_lowers_the_margin() {
    let scenario = armed(8, &[]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 9_600, &[]);
    let now = state.current_tick();
    let staged = |waiting: Option<u64>| {
        restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
            json["memory"]["units"] = remembered((0..5).map(|index: u32| {
                let tile = TilePos::new(41, 10 + i32::try_from(index).unwrap());
                (1_000 + index, UnitKind::Sentinel, tile, now)
            }));
            json["memory"]["census"] = counted(&json["memory"]["units"]);
            json["missions"]["waiting"] = wait(waiting);
        })
    };
    let launches = |mut opponent: Opponent| {
        let trace = opponent.act_traced(&state, &mut OwnEvents::default()).1;
        attack(&trace.unwrap().missions).is_some()
    };
    assert!(
        !launches(staged(None)),
        "remembered defenders ask for twice their value"
    );
    assert!(
        launches(staged(Some(0))),
        "a long wait brings the margin down to even"
    );
}

#[test]
fn an_army_out_of_sight_holds_an_attack_until_waiting_lowers_the_margin() {
    // Five Sentinels seen by East's base a minute ago: the seat no longer
    // knows where they stand, but has not seen them die, so they still ask
    // for twice their value.
    let scenario = armed(8, &[]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 9_600, &[]);
    let seen = state.current_tick() - 1_200;
    let staged = |waiting: Option<u64>| {
        restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
            json["memory"]["units"] = remembered((0..5).map(|index: u32| {
                let tile = TilePos::new(41, 10 + i32::try_from(index).unwrap());
                (1_000 + index, UnitKind::Sentinel, tile, seen)
            }));
            json["memory"]["census"] = counted(&json["memory"]["units"]);
            json["missions"]["waiting"] = wait(waiting);
        })
    };
    let launches = |mut opponent: Opponent| {
        let trace = opponent.act_traced(&state, &mut OwnEvents::default()).1;
        attack(&trace.unwrap().missions).is_some()
    };
    assert!(!launches(staged(None)), "an army out of sight still counts");
    assert!(
        launches(staged(Some(0))),
        "a long wait brings the margin down to even"
    );
}

/// What West sends on its first decision with `west` Sentinels beside its
/// garrison and six East Sentinels remembered at `spots`, just seen: the
/// units of its attack, if it launched one.
fn sent_against(west: usize, spots: &[(i32, i32)]) -> Option<u32> {
    let mut scenario = field();
    for (x, y) in GARRISON {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    let army = (6..=9).flat_map(|x| (7..=12).map(move |y| (x, y)));
    for (x, y) in army.take(west) {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    let state = scenario.build().unwrap();
    let now = state.current_tick();
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["memory"]["units"] =
            remembered(spots.iter().zip(0..).map(|(&(x, y), index)| {
                (1_000 + index, UnitKind::Sentinel, TilePos::new(x, y), now)
            }));
        json["memory"]["census"] = counted(&json["memory"]["units"]);
    });
    let trace = opponent.act_traced(&state, &mut OwnEvents::default()).1;
    attack(&trace.unwrap().missions).map(|mission| mission.units)
}

#[test]
fn an_army_seen_by_its_own_base_holds_nothing_at_home() {
    // Eight East Sentinels by their own base ask an attack for twice their
    // value; home keeps only its floor, the garrison, rather than holding
    // against them as well, so seventeen Sentinels beside it are enough.
    let by_their_base: Vec<(i32, i32)> = (8..=11).flat_map(|y| [(40, y), (41, y)]).collect();
    let sent = sent_against(17, &by_their_base);
    assert!(sent.is_some(), "the army beyond the floor beats them twice");
    assert!(sent.unwrap() <= 17, "the garrison stays home: {sent:?}");
}

#[test]
fn enemies_on_its_side_keep_more_home_than_those_by_their_base() {
    // Six East Sentinels on West's side of the map could reach home before
    // an attack reaches East's start, so home holds against them; by their
    // own base they hold nothing at home and count against the attack alone.
    let near: Vec<(i32, i32)> = (18..=20).flat_map(|x| [(x, 19), (x, 20)]).collect();
    let far: Vec<(i32, i32)> = (9..=11).flat_map(|y| [(40, y), (41, y)]).collect();
    let (near, far) = (sent_against(16, &near), sent_against(16, &far));
    assert!(near.is_some() && far.is_some(), "{near:?} {far:?}");
    assert!(near < far, "{near:?} < {far:?}");
}

#[test]
fn a_launched_attack_keeps_the_margin_its_wait_earned_as_it_sets_out() {
    let scenario = armed(8, &[]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 9_600, &[]);
    let now = state.current_tick();
    let mut members: Vec<UnitId> = WEST.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    members.sort_unstable();
    let staged = |waiting: Option<u64>| {
        restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
            json["memory"]["units"] = remembered((0..5).map(|index: u32| {
                let tile = TilePos::new(41, 10 + i32::try_from(index).unwrap());
                (1_000 + index, UnitKind::Sentinel, tile, now)
            }));
            json["memory"]["census"] = counted(&json["memory"]["units"]);
            json["missions"] = serde_json::json!({
                "next": 1,
                "list": [{
                    "id": 0,
                    "task": {
                        "task": "attack",
                        "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                        "phase": "gather",
                    },
                    "since": now,
                    "units": members,
                    "goal": {"x": 11, "y": 11},
                }],
                "waiting": wait(waiting),
            });
        })
    };
    let decide = |mut opponent: Opponent| {
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let phase = attack(&trace.unwrap().missions).unwrap().phase;
        let waiting =
            serde_json::to_value(opponent.checkpoint()).unwrap()["missions"]["waiting"]["since"]
                .as_u64();
        (phase, hunts(&commands), waiting)
    };
    let (phase, sent, _) = decide(staged(None));
    assert_eq!(phase, Phase::Gather, "{sent:?}");
    assert!(sent.is_empty(), "twice the remembered defenders hold it");
    let (phase, sent, waiting) = decide(staged(Some(0)));
    assert_ne!(phase, Phase::Gather, "the wait that launched it lets it go");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, members);
    assert_eq!(
        waiting,
        Some(0),
        "the wait holds while the army is on its way"
    );
}

#[test]
fn a_losing_attack_withdraws_to_its_rally() {
    let east: Vec<(UnitKind, i32, i32)> = (8..=15)
        .flat_map(|y| [(UnitKind::Sentinel, 40, y), (UnitKind::Sentinel, 41, y)])
        .collect();
    let scenario = armed(8, &east);
    let mut state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    let traces = play(&mut opponent, &mut state, 1_200, &[]);
    let seen = phases(&traces);
    let withdrew = seen
        .iter()
        .position(|phase| *phase == Phase::Withdraw)
        .unwrap_or_else(|| panic!("{seen:?}"));
    assert!(seen[..withdrew].contains(&Phase::Travel), "{seen:?}");
    let rally = traces
        .iter()
        .find_map(|trace| attack(&trace.missions).filter(|mission| mission.phase == Phase::Gather))
        .unwrap()
        .goal;
    let withdrawal = traces
        .iter()
        .find_map(|trace| {
            attack(&trace.missions).filter(|mission| mission.phase == Phase::Withdraw)
        })
        .unwrap();
    assert_eq!(withdrawal.goal, rally);
}

#[test]
fn wounded_units_stay_out_and_wounded_members_leave_between_fights() {
    let mut scenario = armed(8, &[]);
    scenario.units.push(unit(0, UnitKind::Sentinel, 10, 11));
    let state = scenario.build().unwrap();
    let hurt = at(&state, 10, 11);
    let state = wounded(&state, hurt, 25);
    let mut opponent = seat(&scenario, 0);
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let sent = hunts(&commands);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].0.contains(&hurt), "under half health never joins");

    let mut state = state;
    advance_to(&mut state, 12, &commands);
    let member = sent[0].0[0];
    let state = wounded(&state, member, 15);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let rally = sent[0].1;
    assert_eq!(runs(&commands), [(vec![member], rally)]);
    assert!(attack(&trace.unwrap().missions).is_some());
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let members = json["missions"]["list"][0]["units"].as_array().unwrap();
    assert!(!members.contains(&member.0.into()), "{members:?}");
}

#[test]
fn a_stalled_attack_gives_up_its_target_for_a_while() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    let launch = opponent.act(&state, &mut OwnEvents::default());
    let (members, rally) = hunts(&launch).remove(0);
    let mut json = serde_json::to_value(opponent.checkpoint()).unwrap();
    json["missions"]["list"][0]["task"]["phase"] = "travel".into();

    let mut state = state;
    advance_to(&mut state, 12, &[]);
    let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
    let mut opponent = Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).unwrap();
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert_eq!(
        runs(&commands),
        [(members, rally)],
        "idle short of the target, the army returns"
    );
    let mission = attack(&trace.unwrap().missions).unwrap();
    assert_eq!(mission.phase, Phase::Recover);

    advance_to(&mut state, 36, &commands);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert!(
        trace.unwrap().missions.is_empty(),
        "with its only target given up, the attack disbands"
    );
    assert!(hunts(&commands).is_empty(), "and no new one forms");
}

/// Runs a seat of `config` through a raid on home, an attack once the
/// raiders leave, and a second raid while the attack travels. Returns the
/// attack's units before and once the second raid is answered.
fn lifecycle(config: BotConfig) -> (u32, u32) {
    // Scuttlers in sight that take more defenders than the reserve keeps, and
    // raiders out of sight that outweigh the army left home once it attacks.
    let first: Vec<(i32, i32)> = (10..=13).flat_map(|y| [(10, y), (11, y)]).collect();
    let second = [(3, 22), (4, 22)];
    let mut scenario = armed(8, &[]);
    for (x, y) in &first {
        scenario.units.push(unit(1, UnitKind::Scuttler, *x, *y));
    }
    for (x, y) in &second {
        scenario.units.push(unit(1, UnitKind::Warden, *x, *y));
    }
    let mut state = scenario.build().unwrap();
    let ids = |spots: &[(i32, i32)]| -> Vec<UnitId> {
        spots.iter().map(|(x, y)| at(&state, *x, *y)).collect()
    };
    let (scuttlers, raiders) = (ids(&first), ids(&second));
    let mut opponent = seat_with(&scenario, 0, config);
    let mut traces: Vec<Trace> = Vec::new();
    let mut raided = None;
    let mut events = OwnEvents::default();
    while state.current_tick() < 2_400 {
        let now = state.current_tick();
        let (mut commands, trace) = opponent.act_traced(&state, &mut events);
        if now == 1 {
            commands.push(run(1, scuttlers.clone(), 12, 2));
        }
        if let Some(trace) = trace {
            let travelling =
                attack(&trace.missions).is_some_and(|mission| mission.phase == Phase::Travel);
            if travelling && raided.is_none() {
                raided = Some(now);
                commands.push(run(1, raiders.clone(), 6, 11));
            }
            traces.push(trace);
        }
        let ticked = state.tick(&commands);
        events.record(PlayerId(0), &state, &ticked.events);
    }

    let defends = |trace: &Trace| {
        trace
            .missions
            .iter()
            .filter(|mission| matches!(mission.kind, MissionKind::Defend { .. }))
            .copied()
            .collect::<Vec<_>>()
    };
    assert!(
        !defends(&traces[0]).is_empty(),
        "the raid on home is defended first"
    );
    assert!(
        attack(&traces[0].missions).is_none(),
        "leaving too little to attack"
    );
    let released = traces
        .iter()
        .position(|trace| defends(trace).is_empty())
        .expect("the defense lets its units go once the raider leaves");
    let launched = traces
        .iter()
        .position(|trace| attack(&trace.missions).is_some())
        .expect("the freed army attacks");
    assert!(released <= launched);
    assert!(raided.is_some(), "the attack set out");

    let answered = traces
        .iter()
        .position(|trace| trace.tick > raided.unwrap() && !defends(trace).is_empty())
        .expect("the second raid is defended");
    let before = attack(&traces[answered - 1].missions).unwrap();
    assert_eq!(before.phase, Phase::Travel);
    // A defense may first take the units at home and draw on the attack at
    // its next decision.
    let after = traces[answered..traces.len().min(answered + 2)]
        .iter()
        .map(|trace| attack(&trace.missions).map_or(0, |mission| mission.units))
        .min()
        .unwrap();
    (before.units, after)
}

#[test]
fn missions_live_their_lifecycle() {
    let (before, after) = lifecycle(config());
    assert_eq!(
        after, before,
        "the travelling attack keeps its units from the defense"
    );
}

#[test]
fn the_lowest_rung_lends_a_travelling_attack_to_a_defense() {
    let (before, after) = lifecycle(BotConfig::new(
        BotDifficulty::Scrapheap,
        BotStance::Balanced,
        11,
    ));
    assert!(
        after < before,
        "the travelling attack gave units to the defense"
    );
}

#[test]
fn checkpoints_reject_impossible_attacks() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    opponent.act(&state, &mut OwnEvents::default());
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let rejected = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut json = json.clone();
        edit(&mut json["missions"]);
        let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
        Opponent::restore(&checkpoint, &scenario, &state, map(&scenario))
            .err()
            .unwrap()
    };
    assert_eq!(
        rejected(&|missions| missions["waiting"] = wait(Some(5))),
        "checkpoint mission could not have been recorded"
    );
    assert_eq!(
        rejected(&|missions| {
            missions["waiting"] = serde_json::json!({"since": 0, "margin": 2_501});
        }),
        "checkpoint mission could not have been recorded",
        "a margin no rung asks"
    );
    assert_eq!(
        rejected(&|missions| {
            missions["list"][0]["task"]["target"]["anchor"] =
                serde_json::json!({"x": i32::MIN, "y": 0});
        }),
        "checkpoint mission could not have been recorded",
        "a target off the map"
    );
    let mut defend_gathering = json.clone();
    defend_gathering["missions"]["list"][0]["task"] =
        serde_json::json!({"task": "defend", "asset": 0, "phase": "gather"});
    assert!(
        serde_json::from_value::<Checkpoint>(defend_gathering).is_err(),
        "a defense has no gather phase"
    );
}

/// A restored West seat at tick 12 on `scenario`, with `missions` staged.
fn staged(scenario: &Scenario, missions: serde_json::Value) -> (State, Opponent) {
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 12, &[]);
    let opponent = restaged(scenario, &state, missions);
    (state, opponent)
}

/// West on `scenario` restored at `state` under the scenario's config, with
/// `missions` staged.
pub(super) fn restaged(
    scenario: &Scenario,
    state: &State,
    missions: serde_json::Value,
) -> Opponent {
    let mut json = serde_json::to_value(seat(scenario, 0).checkpoint()).unwrap();
    json["missions"] = missions;
    let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
    Opponent::restore(&checkpoint, scenario, state, map(scenario)).unwrap()
}

#[test]
fn anti_air_alone_never_counts_as_an_attack() {
    let mut scenario = field();
    for (x, y) in WEST {
        scenario.units.push(unit(0, UnitKind::Flakhound, x, y));
    }
    let state = scenario.build().unwrap();
    let (_, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert!(attack(&trace.unwrap().missions).is_none());
}

#[test]
fn a_failed_placement_does_not_spare_the_building_there() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let mut opponent = restored_with(&seat(&scenario, 0), &scenario, &state, |json| {
        json["memory"]["failures"] = serde_json::json!([
            {"kind": "foundry", "anchor": {"x": 43, "y": 11}, "at": 0}
        ]);
    });
    let (_, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert_eq!(
        attack(&trace.unwrap().missions).map(|mission| mission.kind),
        Some(east_start())
    );
}

#[test]
fn the_mission_cap_holds_back_an_attack() {
    let cap = crate::missions::MISSION_CAP;
    let mut scenario = armed(8, &[]);
    for index in 0..cap {
        let (x, y) = cap_spot(index);
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    let state = scenario.build().unwrap();
    let home = foundries(&state, PlayerId(0))[0];
    let list: Vec<serde_json::Value> = (0..cap)
        .map(|index| {
            let (x, y) = cap_spot(index);
            let id = at(&state, x, y);
            serde_json::json!({
                "id": index,
                "task": {"task": "defend", "asset": home.0, "phase": {"engage": {"focus": null}}},
                "since": 0,
                "units": [id],
                "goal": {"x": 6, "y": 11},
            })
        })
        .collect();
    let (state, mut opponent) = staged(&scenario, serde_json::json!({"next": cap, "list": list}));
    let (_, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert_eq!(missions.len(), cap);
    assert!(attack(&missions).is_none());
    let checkpoint = opponent.checkpoint();
    assert!(Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).is_ok());
}

#[test]
fn a_travelling_attack_in_contact_keeps_its_units_from_a_defense() {
    let mut scenario = field();
    for (x, y) in [
        (20, 11),
        (21, 11),
        (20, 12),
        (21, 12),
        (22, 11),
        (22, 12),
        (23, 11),
    ] {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    scenario.units.extend([
        unit(1, UnitKind::Sentinel, 28, 11),
        unit(1, UnitKind::Sentinel, 8, 11),
    ]);
    let state = scenario.build().unwrap();
    let mut members: Vec<UnitId> = state
        .units()
        .iter()
        .filter(|unit| unit.player == PlayerId(0) && unit.kind == UnitKind::Sentinel)
        .map(|unit| unit.id)
        .collect();
    members.sort_unstable();
    let missions = serde_json::json!({
        "next": 1,
        "list": [{
            "id": 0,
            "task": {
                "task": "attack",
                "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                "phase": "travel",
            },
            "since": 0,
            "units": members,
            "goal": {"x": 42, "y": 11},
        }],
    });
    let (state, mut opponent) = staged(&scenario, missions);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert!(
        hunts(&commands)
            .iter()
            .all(|(units, _)| units.iter().all(|id| !members.contains(id))
                || units.len() == members.len())
    );
    let mission = attack(&trace.unwrap().missions).unwrap();
    assert_eq!(
        mission.units as usize,
        members.len(),
        "no fighting attacker was taken"
    );
}

#[test]
fn reinforcements_gather_before_the_attack_sets_out() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let mut gathered: Vec<UnitId> = WEST[..6].iter().map(|(x, y)| at(&state, *x, *y)).collect();
    gathered.sort_unstable();
    let missions = serde_json::json!({
        "next": 1,
        "list": [{
            "id": 0,
            "task": {
                "task": "attack",
                "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                "phase": "gather",
            },
            "since": 0,
            "units": gathered,
            "goal": {"x": 11, "y": 11},
        }],
    });
    let (state, mut opponent) = staged(&scenario, missions);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let sent = hunts(&commands);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0].0.iter().all(|id| !gathered.contains(id)),
        "only the recruits move"
    );
    assert_eq!(
        attack(&trace.unwrap().missions).unwrap().phase,
        Phase::Gather
    );
}

/// `scenario`'s West seat, under the scenario's config, remembering `count`
/// East Sentinels seen now on West's side of the field, free to walk to its
/// home.
fn remembering(scenario: &Scenario, state: &State, count: i32) -> Opponent {
    remembering_as(scenario, state, UnitKind::Sentinel, count)
}

/// [`remembering`] East units of `kind`.
fn remembering_as(scenario: &Scenario, state: &State, kind: UnitKind, count: i32) -> Opponent {
    let config = scenario.players[0].bot_config.unwrap();
    restored_with(&seat_with(scenario, 0, config), scenario, state, |json| {
        json["memory"]["units"] = remembered((0..count).map(|index| {
            // On West's side of the field, nearer its start than East's:
            // they could come home while an attack is away.
            let tile = TilePos::new(18 + index % 4, 8 + index / 4);
            let id = 1_000 + u32::try_from(index).unwrap();
            (id, kind, tile, state.current_tick())
        }));
        json["memory"]["census"] = counted(&json["memory"]["units"]);
    })
}

#[test]
fn an_enemy_army_that_could_walk_home_holds_an_attack_the_seat_could_launch() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let launches = |count| {
        let trace = remembering(&scenario, &state, count)
            .act_traced(&state, &mut OwnEvents::default())
            .1;
        attack(&trace.unwrap().missions).is_some()
    };
    assert!(launches(0), "premise: the army can attack");
    assert!(
        !launches(12),
        "an army as large as its own could come while it is away"
    );
}

#[test]
fn a_turtle_keeps_more_at_home_than_an_aggressive_seat() {
    let sent = |stance: BotStance| -> usize {
        let mut scenario = armed(8, &[]);
        scenario.players[0].bot_config = Some(BotConfig::new(BotDifficulty::Standard, stance, 11));
        let state = scenario.build().unwrap();
        let commands = remembering(&scenario, &state, 4).act(&state, &mut OwnEvents::default());
        hunts(&commands).iter().map(|(units, _)| units.len()).sum()
    };
    assert!(sent(BotStance::Turtle) < sent(BotStance::Aggressive));
}

#[test]
fn home_lets_less_leave_against_enemies_that_beat_its_army() {
    // West's army is Sentinels. Lancers beat them, so home lets less of it
    // go while Lancers in sight could come than while Sentinels worth more
    // could.
    let leaves = |kind: UnitKind, count: i32| {
        let east: Vec<_> = (0..count).map(|i| (kind, 14 + i % 2, 9 + i / 2)).collect();
        let scenario = armed(8, &east);
        let state = scenario.build().unwrap();
        let observation =
            aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0));
        let model = map(&scenario);
        let mut memory = crate::memory::Memory::default();
        memory.observe(&observation);
        assert_eq!(
            memory.units().len(),
            usize::try_from(count).unwrap(),
            "premise: West sees them"
        );
        let frame = crate::frame::HomeFrame::of(&observation, &model).unwrap();
        crate::missions::Scratch::new(
            &observation,
            &model,
            frame,
            &memory,
            BotStance::Balanced,
            middling(),
            &crate::missions::Missions::default(),
        )
        .payload
    };
    assert!(
        4 * UnitKind::Lancer.stats().cost < 5 * UnitKind::Sentinel.stats().cost,
        "premise: the Lancers are worth less"
    );
    let (lancers, sentinels) = (leaves(UnitKind::Lancer, 4), leaves(UnitKind::Sentinel, 5));
    assert!(
        lancers < sentinels,
        "{lancers} against Lancers, {sentinels} against Sentinels"
    );
}

#[test]
fn defenders_out_count_toward_the_reserve_and_defense_takes_it_too() {
    let mut scenario = armed(8, &[]);
    for (x, y) in [(6, 8), (7, 8)] {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    // Sentinels trade evenly with Sentinels, so the defense takes no more of
    // them than the raiders cost.
    for y in 10..=11 {
        for x in [10, 11] {
            scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
        }
    }
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    let defense = missions
        .iter()
        .find(|mission| matches!(mission.kind, MissionKind::Defend { .. }))
        .unwrap_or_else(|| panic!("{missions:?}"));
    let defenders = hunts(&commands)
        .into_iter()
        .find(|(_, goal)| *goal == defense.goal)
        .unwrap()
        .0;
    assert!(
        GARRISON
            .iter()
            .all(|(x, y)| defenders.contains(&at(&state, *x, *y))),
        "the units the reserve keeps home defend it"
    );
    assert!(
        attack(&missions).is_some(),
        "the defenders out keep the reserve, so the rest may attack: {missions:?}"
    );
}

/// Spots for a second West army row behind `WEST`.
const REAR: [(i32, i32); 8] = [
    (6, 7),
    (7, 7),
    (8, 7),
    (9, 7),
    (6, 8),
    (7, 8),
    (8, 8),
    (9, 8),
];

/// Two unarmed East buildings in sight of West's army.
const OUTPOSTS: [(i32, i32); 2] = [(13, 4), (13, 15)];

/// The field with West's garrison and an army worth two attacks, and East's
/// two outposts in its sight.
fn doubled() -> Scenario {
    let mut scenario = armed(8, &[]);
    for (x, y) in REAR {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    for (x, y) in OUTPOSTS {
        scenario.buildings.push(BuildingSpec {
            player: 1,
            kind: BuildingKind::Fabricator,
            x,
            y,
        });
    }
    scenario
}

#[test]
fn an_army_worth_two_attacks_launches_one_with_everything() {
    let scenario = doubled();
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let attacks: Vec<MissionStatus> = trace
        .unwrap()
        .missions
        .into_iter()
        .filter(|mission| matches!(mission.kind, MissionKind::Attack { .. }))
        .collect();
    let [attack] = attacks[..] else {
        panic!("{attacks:?}");
    };
    let [(sent, _)] = &hunts(&commands)[..] else {
        panic!("{commands:?}");
    };
    assert_eq!(sent.len(), attack.units as usize);
    assert_eq!(
        sent.len(),
        WEST.len() + REAR.len(),
        "the whole free army beyond the garrison goes together"
    );
}

#[test]
fn mirrored_seats_launch_mirrored_attacks() {
    // Each seat's army worth two attacks, and a Kestrel spotting two enemy
    // outposts far from either army, so no defense takes the army first.
    let mut scenario = armed(8, &[]);
    for (x, y) in REAR {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    scenario.units.push(unit(0, UnitKind::Kestrel, 22, 10));
    let (width, height) = (48, 24);
    for (x, y) in GARRISON.into_iter().chain(WEST).chain(REAR) {
        scenario
            .units
            .push(unit(1, UnitKind::Sentinel, width - 1 - x, height - 1 - y));
    }
    scenario
        .units
        .push(unit(1, UnitKind::Kestrel, width - 1 - 22, height - 1 - 10));
    let (w, h) = BuildingKind::Fabricator.size();
    for (x, y) in [(28, 3), (28, 17)] {
        scenario.buildings.push(BuildingSpec {
            player: 1,
            kind: BuildingKind::Fabricator,
            x,
            y,
        });
        scenario.buildings.push(BuildingSpec {
            player: 0,
            kind: BuildingKind::Fabricator,
            x: width - w - x,
            y: height - h - y,
        });
    }
    let state = scenario.build().unwrap();
    let (west, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let east = seat(&scenario, 1).act(&state, &mut OwnEvents::default());
    let attacks = trace
        .unwrap()
        .missions
        .iter()
        .filter(|mission| matches!(mission.kind, MissionKind::Attack { .. }))
        .count();
    assert_eq!(attacks, 1, "premise: {west:?}");
    assert_eq!(mirror(&state, west), east);
}

#[test]
fn a_checkpoint_with_an_attack_under_way_resumes_identically() {
    // Prime's marching army included.
    for config in [config(), rung(BotDifficulty::Prime)] {
        let mut scenario = doubled();
        scenario.players[0].bot_config = Some(config);
        let mut state = scenario.build().unwrap();
        let mut opponent = seat_with(&scenario, 0, config);
        let traces = play(&mut opponent, &mut state, 96, &[]);
        let attacks = |trace: &Trace| {
            trace
                .missions
                .iter()
                .filter(|mission| matches!(mission.kind, MissionKind::Attack { .. }))
                .count()
        };
        assert_eq!(
            traces.last().map(attacks),
            Some(1),
            "premise: one under way"
        );
        let ticks = 600 - state.current_tick();
        resumes_identically(&mut opponent, &scenario, &mut state, ticks);
    }
}

#[test]
fn a_won_defense_frees_its_army_for_a_counterattack() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let home = foundries(&state, PlayerId(0))[0];
    let mut defenders: Vec<UnitId> = WEST.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    defenders.sort_unstable();
    let (mut state, mut opponent) = staged(
        &scenario,
        serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {"task": "defend", "asset": home.0, "phase": "recover"},
                "since": 12,
                "units": defenders,
                "goal": {"x": 6, "y": 11},
            }],
        }),
    );
    let (_, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert!(
        attack(&missions).is_none(),
        "the army still guards home: {missions:?}"
    );

    advance_to(&mut state, 12 + 600, &[]);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let missions = trace.unwrap().missions;
    assert!(
        missions
            .iter()
            .all(|mission| !matches!(mission.kind, MissionKind::Defend { .. })),
        "{missions:?}"
    );
    let mission = attack(&missions).expect("the freed army attacks");
    assert_eq!(mission.phase, Phase::Gather);
    let [(sent, goal)] = &hunts(&commands)[..] else {
        panic!("{commands:?}");
    };
    assert_eq!(*goal, mission.goal);
    assert!(
        sent.iter().any(|unit| defenders.contains(unit)),
        "the defenders lead the counterattack: {sent:?}"
    );
}

#[test]
fn anti_air_near_the_rally_escorts_an_attack() {
    let escorted = |flak: (i32, i32)| {
        let mut scenario = armed(8, &[]);
        scenario
            .units
            .push(unit(0, UnitKind::Flakhound, flak.0, flak.1));
        let state = scenario.build().unwrap();
        let flakhound = at(&state, flak.0, flak.1);
        let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
        let mission = attack(&trace.unwrap().missions).expect("premise: an attack forms");
        let [(sent, _)] = &hunts(&commands)[..] else {
            panic!("{commands:?}");
        };
        assert_eq!(sent.len(), mission.units as usize);
        sent.contains(&flakhound)
    };
    assert!(escorted((10, 11)), "beside the rally");
    assert!(
        escorted((1, 22)),
        "free anti-air goes along wherever it waits"
    );
}

#[test]
fn a_unit_sitting_out_a_stalled_route_or_firing_position_joins_no_new_attack() {
    let scenario = armed(8, &[]);
    let state = scenario.build().unwrap();
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let [(sent, _)] = &hunts(&commands)[..] else {
        panic!("premise: an attack forms: {commands:?}");
    };
    let stuck = sent[0];
    for reason in [
        aftermine_sim::StallReason::NoRoute,
        aftermine_sim::StallReason::NoFiringPosition,
    ] {
        let mut events = OwnEvents::default();
        events.record(
            PlayerId(0),
            &state,
            &[aftermine_sim::Event::OrderStalled {
                unit: stuck,
                player: PlayerId(0),
                pos: state.unit(stuck).unwrap().pos,
                reason,
            }],
        );
        let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut events);
        let mission = attack(&trace.unwrap().missions).expect("the rest still attack");
        let [(sent, _)] = &hunts(&commands)[..] else {
            panic!("{reason:?}: {commands:?}");
        };
        assert!(!sent.contains(&stuck), "{reason:?}: {sent:?}");
        assert_eq!(
            sent.len(),
            mission.units as usize,
            "members are the units sent"
        );
    }
}

/// West's army with a Kestrel over the middle of the field, and East's
/// `buildings` with `guards` beside them.
fn targets(buildings: &[(BuildingKind, i32, i32)], guards: &[(i32, i32)]) -> Scenario {
    let east: Vec<(UnitKind, i32, i32)> = guards
        .iter()
        .map(|(x, y)| (UnitKind::Sentinel, *x, *y))
        .collect();
    let mut scenario = armed(8, &east);
    scenario.units.push(unit(0, UnitKind::Kestrel, 30, 10));
    for (kind, x, y) in buildings {
        scenario.buildings.push(BuildingSpec {
            player: 1,
            kind: *kind,
            x: *x,
            y: *y,
        });
    }
    scenario
}

fn target_of(scenario: &Scenario, config: BotConfig) -> TilePos {
    let state = scenario.build().unwrap();
    let (commands, trace) =
        seat_with(scenario, 0, config).act_traced(&state, &mut OwnEvents::default());
    match attack(&trace.unwrap().missions).map(|mission| mission.kind) {
        Some(MissionKind::Attack { anchor, .. }) => anchor,
        other => panic!("premise: an attack forms: {other:?} {commands:?}"),
    }
}

#[test]
fn the_upper_rungs_go_after_the_unguarded_target() {
    let (guarded, open) = (TilePos::new(24, 2), TilePos::new(26, 17));
    let scenario = targets(
        &[
            (BuildingKind::Fabricator, guarded.x, guarded.y),
            (BuildingKind::Fabricator, open.x, open.y),
        ],
        &[(24, 5), (25, 5), (26, 5), (27, 5)],
    );
    let prime = rung(BotDifficulty::Prime);
    assert_eq!(target_of(&scenario, prime), open);
    assert_eq!(
        target_of(&scenario, rung(BotDifficulty::Standard)),
        guarded,
        "Standard takes the nearer one, guards or not"
    );
}

#[test]
fn the_lowest_rung_marches_on_a_foundry() {
    let scenario = targets(&[(BuildingKind::Crucible, 34, 10)], &[]);
    let mut scenario = scenario;
    scenario.units.push(unit(0, UnitKind::Kestrel, 40, 12));
    let scrapheap = rung(BotDifficulty::Scrapheap);
    assert_eq!(target_of(&scenario, scrapheap), TilePos::new(43, 11));
    assert_eq!(
        target_of(&scenario, config()),
        TilePos::new(34, 10),
        "Standard takes the richer, nearer Crucible"
    );
}

#[test]
fn a_target_out_of_reach_gives_way_to_one_the_army_can_beat() {
    // Six Turrets behind East's Crucible ask more than West's army at any
    // margin; the Fabricator in the open asks only the stance minimum.
    let (crucible, open) = (TilePos::new(34, 10), TilePos::new(26, 17));
    let mut scenario = targets(
        &[
            (BuildingKind::Crucible, crucible.x, crucible.y),
            (BuildingKind::Fabricator, open.x, open.y),
        ],
        &[],
    );
    for y in 8..14 {
        scenario.buildings.push(BuildingSpec {
            player: 1,
            kind: BuildingKind::Turret,
            x: 37,
            y,
        });
    }
    let state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let anchor = |trace: Option<Trace>| match attack(&trace.unwrap().missions).map(|m| m.kind) {
        Some(MissionKind::Attack { anchor, .. }) => Some(anchor),
        _ => None,
    };
    assert_eq!(
        anchor(trace),
        Some(open),
        "Standard goes after the Fabricator while the Crucible is out of reach"
    );
    // Regrouping, the attack holds that target while the Crucible, still the
    // most valuable, stays out of reach.
    let mut state = state;
    advance_to(&mut state, 12, &commands);
    let trace = opponent.act_traced(&state, &mut OwnEvents::default()).1;
    assert_eq!(anchor(trace), Some(open));

    let scrapheap = rung(BotDifficulty::Scrapheap);
    let state = scenario.build().unwrap();
    let (_, trace) =
        seat_with(&scenario, 0, scrapheap).act_traced(&state, &mut OwnEvents::default());
    assert_eq!(
        anchor(trace),
        None,
        "the lowest rung waits for the target it wants"
    );
}

#[test]
fn a_regrouping_attack_whose_target_fell_goes_after_another_it_knows() {
    // The Fabricator the attack went after is gone; another, about as far
    // from home, stands in the Kestrel's sight.
    let open = TilePos::new(26, 17);
    let scenario = targets(&[(BuildingKind::Fabricator, open.x, open.y)], &[]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 12, &[]);
    let mut members: Vec<UnitId> = WEST.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    members.sort_unstable();
    let missions = serde_json::json!({
        "next": 1,
        "list": [{
            "id": 0,
            "task": {
                "task": "attack",
                "target": {"owner": 1, "building": "fabricator", "anchor": {"x": 24, "y": 2}},
                "phase": "recover",
            },
            "since": 0,
            "units": members,
            "goal": {"x": 9, "y": 11},
        }],
    });
    let mut opponent = restaged(&scenario, &state, missions);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let mission = attack(&trace.unwrap().missions).expect("the attack goes on");
    assert_eq!(
        mission.kind,
        MissionKind::Attack {
            owner: PlayerId(1),
            building: BuildingKind::Fabricator,
            anchor: open,
        }
    );
    assert_eq!(mission.phase, Phase::Travel);
    assert!(
        hunts(&commands).contains(&(members, mission.goal)),
        "the army sets out for it: {commands:?}"
    );
}

/// The field with West's garrison and army at home, two West Sentinels
/// beside East's start Foundry, worn to its last point of health, and East's
/// other Foundry out of West's sight; with the start Foundry and the two
/// Sentinels.
fn worn_start() -> (Scenario, State, BuildingId, Vec<UnitId>) {
    let mut scenario = armed(8, &[]);
    for y in [11, 12] {
        scenario.units.push(unit(0, UnitKind::Sentinel, 41, y));
    }
    scenario
        .buildings
        .push(building(1, BuildingKind::Foundry, 30, 20));
    let state = scenario.build().unwrap();
    let start = state
        .buildings()
        .iter()
        .find(|building| building.anchor == TilePos::new(43, 11))
        .unwrap()
        .id;
    let state = damaged(&state, start, 1);
    let killers = vec![at(&state, 41, 11), at(&state, 41, 12)];
    (scenario, state, start, killers)
}

#[test]
fn no_attack_sets_out_for_a_start_seen_cleared() {
    let (scenario, mut state, start, killers) = worn_start();
    let raze = PlayerCommand {
        player: PlayerId(0),
        command: Command::Attack {
            units: killers,
            target: AttackTarget::Building(start),
            queue: false,
        },
    };
    advance_to(&mut state, 24, &[raze]);
    assert_eq!(
        foundries(&state, PlayerId(1)).len(),
        1,
        "premise: East's start Foundry fell"
    );
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert_eq!(attack(&trace.unwrap().missions), None, "{commands:?}");
}

#[test]
fn an_attack_that_razes_a_start_does_not_go_back_to_it() {
    let (mut scenario, mut state, _, killers) = worn_start();
    scenario.players[0].bot_config = Some(rung(BotDifficulty::Standard));
    advance_to(&mut state, 36, &[]);
    let missions = serde_json::json!({
        "next": 1,
        "list": [{
            "id": 0,
            "task": {
                "task": "attack",
                "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                "phase": {"engage": {"focus": null, "progressed": state.current_tick()}},
            },
            "since": state.current_tick(),
            "units": killers,
            "goal": {"x": 42, "y": 11},
        }],
    });
    let mut opponent = restaged(&scenario, &state, missions);
    let until = state.current_tick() + 1_200;
    let traces = play(&mut opponent, &mut state, until, &[]);
    assert_eq!(
        foundries(&state, PlayerId(1)).len(),
        1,
        "premise: the attack razed East's start Foundry"
    );
    let home = traces
        .iter()
        .position(|trace| {
            attack(&trace.missions).is_some_and(|mission| {
                (mission.kind, mission.phase) == (east_start(), Phase::Recover)
            })
        })
        .expect("the attack turns home");
    // Out of sight, the cleared start would read as held again.
    for trace in &traces[home..] {
        if let Some(mission) = attack(&trace.missions) {
            assert!(
                mission.kind != east_start() || mission.phase == Phase::Recover,
                "tick {}: {mission:?}",
                trace.tick
            );
        }
    }
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    assert_eq!(
        json["memory"]["abandoned"],
        serde_json::json!([]),
        "razing a start gives nothing up"
    );
}

#[test]
fn the_lowest_rung_sometimes_attacks_into_an_army_it_cannot_beat() {
    // Four East Sentinels in West's sight, out of reach, outweigh West's
    // seven by Standard's margin.
    let east: Vec<(UnitKind, i32, i32)> = (8..12).map(|y| (UnitKind::Sentinel, 15, y)).collect();
    let scenario = armed(7, &east);
    let state = scenario.build().unwrap();
    let launches = |config: BotConfig| {
        let (_, trace) =
            seat_with(&scenario, 0, config).act_traced(&state, &mut OwnEvents::default());
        attack(&trace.unwrap().missions).is_some()
    };
    let seeds = 0..20;
    for seed in seeds.clone() {
        let standard = BotConfig::new(BotDifficulty::Standard, BotStance::Balanced, seed);
        assert!(!launches(standard), "Standard judges the army right");
    }
    let scrapheap = |seed| BotConfig::new(BotDifficulty::Scrapheap, BotStance::Balanced, seed);
    assert!(
        seeds.clone().any(|seed| launches(scrapheap(seed))),
        "some Scrapheap underrates it"
    );
    assert!(
        !seeds.clone().all(|seed| launches(scrapheap(seed))),
        "not every Scrapheap does"
    );
}

/// Where the travelling attack's army stands, mid-field.
const ADVANCED: [(i32, i32); 7] = [
    (20, 11),
    (21, 11),
    (20, 12),
    (21, 12),
    (22, 11),
    (22, 12),
    (23, 11),
];

/// The field with West's garrison and army at home, and an attack of seven
/// Sentinels mid-field, `difficulty` deciding.
pub(super) fn advanced(difficulty: BotDifficulty, east: &[(UnitKind, i32, i32)]) -> Scenario {
    let mut scenario = armed(8, east);
    for (x, y) in ADVANCED {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    scenario.players[0].bot_config = Some(rung(difficulty));
    scenario
}

/// An attack on East's Foundry in `phase` since `since`, of the Sentinels at
/// `ADVANCED`.
pub(super) fn under_way(
    state: &State,
    phase: &serde_json::Value,
    since: u64,
) -> (Vec<UnitId>, serde_json::Value) {
    let mut members: Vec<UnitId> = ADVANCED.iter().map(|(x, y)| at(state, *x, *y)).collect();
    members.sort_unstable();
    let missions = serde_json::json!({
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
            "goal": {"x": 42, "y": 11},
        }],
    });
    (members, missions)
}

#[test]
fn the_upper_rungs_send_new_units_after_an_attack_under_way() {
    for (difficulty, joins) in [
        (BotDifficulty::Veteran, true),
        (BotDifficulty::Standard, false),
    ] {
        let scenario = advanced(difficulty, &[]);
        let mut state = scenario.build().unwrap();
        let (members, missions) = under_way(&state, &"travel".into(), 0);
        advance_to(&mut state, 36, &[run(0, members.clone(), 30, 11)]);
        let mut opponent = restaged(&scenario, &state, missions);
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let home: Vec<UnitId> = WEST.iter().map(|(x, y)| at(&state, *x, *y)).collect();
        let sent: Vec<(Vec<UnitId>, TilePos)> = hunts(&commands)
            .into_iter()
            .filter(|(units, _)| units.iter().any(|id| home.contains(id)))
            .collect();
        let mission = attack(&trace.unwrap().missions).unwrap();
        if joins {
            let [(units, goal)] = &sent[..] else {
                panic!("{difficulty:?}: {commands:?}");
            };
            assert!(
                goal.chebyshev(TilePos::new(43, 11)) <= 2,
                "{difficulty:?} sends them to the target: {goal:?}"
            );
            assert_eq!(mission.units as usize, members.len() + units.len());
        } else {
            assert!(sent.is_empty(), "{difficulty:?} leaves them home: {sent:?}");
            assert_eq!(mission.units as usize, members.len());
        }
    }
}

#[test]
fn prime_sends_new_units_to_its_army_and_veteran_to_its_target() {
    // Units freed while an attack travels join it. Prime's go to its army,
    // then on with it, rather than past it to the target on their own;
    // Veteran's walk straight at the target.
    for difficulty in [BotDifficulty::Prime, BotDifficulty::Veteran] {
        let scenario = advanced(difficulty, &[]);
        let mut state = scenario.build().unwrap();
        let (members, missions) = under_way(&state, &"travel".into(), 0);
        advance_to(&mut state, 36, &[run(0, members.clone(), 30, 11)]);
        let mut opponent = restaged(&scenario, &state, missions);
        let commands = opponent.act(&state, &mut OwnEvents::default());
        let home: Vec<UnitId> = WEST.iter().map(|(x, y)| at(&state, *x, *y)).collect();
        let from_home = |orders: Vec<(Vec<UnitId>, TilePos)>| -> Vec<TilePos> {
            orders
                .into_iter()
                .filter(|(units, _)| units.iter().any(|id| home.contains(id)))
                .map(|(_, goal)| goal)
                .collect()
        };
        let (advanced_to, hunted_to) =
            (from_home(advances(&commands)), from_home(hunts(&commands)));
        let target = TilePos::new(43, 11);
        if difficulty == BotDifficulty::Prime {
            let tiles: Vec<TilePos> = members
                .iter()
                .map(|id| state.unit(*id).unwrap().tile())
                .collect();
            assert!(
                matches!(&advanced_to[..], [goal] if tiles.contains(goal)),
                "{commands:?}"
            );
            assert!(
                matches!(&hunted_to[..], [goal] if goal.chebyshev(target) <= 2),
                "then on with it: {commands:?}"
            );
        } else {
            assert!(advanced_to.is_empty(), "{commands:?}");
            assert!(
                matches!(&hunted_to[..], [goal] if goal.chebyshev(target) <= 2),
                "{commands:?}"
            );
        }
    }
}

#[test]
fn prime_advances_on_its_way_in_where_veteran_hunts() {
    // An army of Lancers and Sentinels sets out with no known gun on its
    // way. Prime's advances as one, so its quicker Sentinels keep its slower
    // Lancers' pace past what they meet; Veteran's hunts, each unit
    // stopping for the first enemy it meets.
    assert_ne!(
        UnitKind::Lancer.stats().speed,
        UnitKind::Sentinel.stats().speed,
        "premise: they move at different speeds"
    );
    for difficulty in [BotDifficulty::Prime, BotDifficulty::Veteran] {
        let mut scenario = field();
        garrison(&mut scenario);
        for (index, (x, y)) in ADVANCED.into_iter().enumerate() {
            let kind = if index < 4 {
                UnitKind::Lancer
            } else {
                UnitKind::Sentinel
            };
            scenario.units.push(unit(0, kind, x, y));
        }
        scenario.players[0].bot_config = Some(rung(difficulty));
        let state = scenario.build().unwrap();
        let (members, missions) = under_way(&state, &"gather".into(), 0);
        let (commands, trace) =
            restaged(&scenario, &state, missions).act_traced(&state, &mut OwnEvents::default());
        let phase = attack(&trace.unwrap().missions).map(|mission| mission.phase);
        assert_eq!(phase, Some(Phase::Travel), "premise: it sets out");
        let all = |orders: Vec<(Vec<UnitId>, TilePos)>| {
            orders.into_iter().any(|(mut units, _)| {
                units.sort_unstable();
                units == members
            })
        };
        if difficulty == BotDifficulty::Prime {
            assert!(all(advances(&commands)), "{commands:?}");
            assert!(!all(hunts(&commands)), "{commands:?}");
        } else {
            assert!(all(hunts(&commands)), "{commands:?}");
            assert!(advances(&commands).is_empty(), "{commands:?}");
        }
    }
}

#[test]
fn once_in_contact_prime_s_army_hunts() {
    // An army that advanced on its way in meets an East Sentinel: Prime's
    // hunts as one from there, where Veteran's, hunting already, needs no
    // new order.
    for difficulty in [BotDifficulty::Prime, BotDifficulty::Veteran] {
        let scenario = advanced(difficulty, &[(UnitKind::Sentinel, 28, 11)]);
        let state = scenario.build().unwrap();
        let (members, missions) = under_way(&state, &"travel".into(), 0);
        let (commands, trace) =
            restaged(&scenario, &state, missions).act_traced(&state, &mut OwnEvents::default());
        assert!(
            matches!(
                attack(&trace.unwrap().missions).map(|mission| mission.phase),
                Some(Phase::Engage)
            ),
            "{difficulty:?}: premise: it meets the enemy"
        );
        let hunted = hunts(&commands).into_iter().any(|(mut units, _)| {
            units.sort_unstable();
            units == members
        });
        assert_eq!(hunted, difficulty == BotDifficulty::Prime, "{commands:?}");
    }
}

#[test]
fn a_fight_that_stops_making_progress_ends_on_time() {
    // An East Turret in contact with the attack, short of its reach, keeps
    // no rung fighting past the fight's time.
    for difficulty in [BotDifficulty::Standard, BotDifficulty::Prime] {
        let mut scenario = advanced(difficulty, &[]);
        scenario.buildings.push(BuildingSpec {
            player: 1,
            kind: BuildingKind::Turret,
            x: 30,
            y: 11,
        });
        let mut state = scenario.build().unwrap();
        advance_to(&mut state, 3_588, &[]);
        let (members, missions) = under_way(
            &state,
            &serde_json::json!({"engage": {"focus": null, "progressed": 0}}),
            0,
        );
        advance_to(&mut state, 3_600, &[run(0, members, 20, 16)]);
        let mut opponent = restaged(&scenario, &state, missions);
        let (_, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let mission = attack(&trace.unwrap().missions).unwrap();
        assert_eq!(mission.phase, Phase::Recover, "{difficulty:?}");
    }
}

#[test]
fn an_army_that_cleared_its_way_goes_on_to_the_target_it_knows() {
    // Seven Sentinels idle in sight of East's Foundry, short of their aggro,
    // with nothing armed left around them.
    let spots: Vec<(i32, i32)> = (10..=12)
        .flat_map(|y| [(36, y), (37, y)])
        .chain([(36, 13)])
        .collect();
    let mut scenario = armed(8, &[]);
    for (x, y) in &spots {
        scenario.units.push(unit(0, UnitKind::Sentinel, *x, *y));
    }
    let mut state = scenario.build().unwrap();
    let foundry = foundries(&state, PlayerId(1))[0];
    let mut members: Vec<UnitId> = spots.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    members.sort_unstable();
    advance_to(&mut state, 3_600, &[]);
    for (since, goes_on) in [(3_588, true), (0, false)] {
        let missions = serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {
                    "task": "attack",
                    "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                    "phase": {"engage": {"focus": null, "progressed": since}},
                },
                "since": since,
                "units": members,
                "goal": {"x": 42, "y": 11},
            }],
        });
        let mut opponent = restaged(&scenario, &state, missions);
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let phase = attack(&trace.unwrap().missions).unwrap().phase;
        let shot = commands.iter().any(|command| {
            command.command
                == Command::Attack {
                    units: members.clone(),
                    target: AttackTarget::Building(foundry),
                    queue: false,
                }
        });
        if goes_on {
            assert_eq!(phase, Phase::Engage);
            assert!(shot, "{commands:?}");
        } else {
            assert_eq!(phase, Phase::Recover, "the fight's time bounds it");
            assert!(!shot);
        }
    }
}

/// The attack of [`under_way`] fighting since tick 0 at tick 3,600, still
/// busy, in contact with an East Turret short of its reach and an East
/// Sentinel short of its aggro, with `tally` as what the fight last knew of
/// them, offset from what West knows now.
fn fighting(
    difficulty: BotDifficulty,
    tally: Option<(i64, i64)>,
) -> (Scenario, State, Opponent, Vec<UnitId>) {
    let mut scenario = advanced(difficulty, &[(UnitKind::Sentinel, 28, 15)]);
    scenario.buildings.push(BuildingSpec {
        player: 1,
        kind: BuildingKind::Turret,
        x: 30,
        y: 11,
    });
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 3_588, &[]);
    let (members, mut missions) = under_way(
        &state,
        &serde_json::json!({"engage": {"focus": null, "progressed": 0}}),
        0,
    );
    advance_to(&mut state, 3_600, &[run(0, members.clone(), 20, 16)]);
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let known = |hp: u32| i64::from(hp);
    let buildings: i64 = observation
        .enemy_buildings
        .iter()
        .map(|building| known(building.hp))
        .sum();
    let units: i64 = observation
        .enemy_units
        .iter()
        .map(|enemy| known(enemy.hp))
        .sum();
    assert!(
        buildings > 0 && units > 0,
        "premise: both in sight: {buildings} {units}"
    );
    if let Some((more_buildings, more_units)) = tally {
        missions["list"][0]["task"]["phase"]["engage"]["tally"] = serde_json::json!({
            "buildings": buildings + more_buildings,
            "units": units + more_units,
        });
    }
    let opponent = restaged(&scenario, &state, missions);
    (scenario, state, opponent, members)
}

#[test]
fn a_fight_goes_on_past_its_time_only_while_it_makes_progress() {
    for (tally, goes_on, why) in [
        (Some((1, 0)), true, "a building lost health"),
        (
            Some((0, 1)),
            true,
            "the units around the army reached a new low",
        ),
        (Some((0, 0)), false, "nothing lost"),
        (Some((-1, -1)), false, "more than before, but no new low"),
        (None, false, "the fight's first reading"),
    ] {
        for difficulty in [BotDifficulty::Salvage, BotDifficulty::Standard] {
            let (_, state, mut opponent, members) = fighting(difficulty, tally);
            let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
            let mission = attack(&trace.unwrap().missions).unwrap();
            let ordered = runs(&commands)
                .into_iter()
                .chain(hunts(&commands))
                .any(|(units, _)| units.iter().any(|id| members.contains(id)));
            if goes_on {
                assert_eq!(mission.phase, Phase::Engage, "{difficulty:?}: {why}");
                assert!(!ordered, "{difficulty:?}: {why}: {commands:?}");
            } else {
                assert_eq!(mission.phase, Phase::Recover, "{difficulty:?}: {why}");
            }
        }
    }
}

#[test]
fn a_fight_keeps_the_lowest_units_it_saw_and_resumes_identically() {
    let (scenario, mut state, mut opponent, _) = fighting(BotDifficulty::Standard, Some((1, -1)));
    let commands = opponent.act(&state, &mut OwnEvents::default());
    let json = serde_json::to_value(opponent.checkpoint()).unwrap();
    let tally = &json["missions"]["list"][0]["task"]["phase"]["engage"]["tally"];
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let units: u64 = observation
        .enemy_units
        .iter()
        .map(|enemy| u64::from(enemy.hp))
        .sum();
    assert_eq!(tally["units"], units - 1, "the low holds");
    state.tick(&commands);
    resumes_identically(&mut opponent, &scenario, &mut state, 600);
}

#[test]
fn progress_never_holds_an_outweighed_fight() {
    // Twelve East Sentinels in contact with seven attackers, short of their
    // aggro: clearly outweighed at any rung.
    let east: Vec<(UnitKind, i32, i32)> = (28..30)
        .flat_map(|x| (7..13).map(move |y| (UnitKind::Sentinel, x + i32::from(y % 2 == 0), y)))
        .collect();
    let scenario = advanced(BotDifficulty::Prime, &east);
    let mut state = scenario.build().unwrap();
    let (_, missions) = under_way(
        &state,
        &serde_json::json!({"engage": {"focus": null, "tally": {"buildings": u64::MAX, "units": u64::MAX}, "progressed": 0}}),
        0,
    );
    advance_to(&mut state, 12, &[]);
    let mut opponent = restaged(&scenario, &state, missions);
    let (_, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let mission = attack(&trace.unwrap().missions).unwrap();
    assert_eq!(mission.phase, Phase::Withdraw);
}

/// Who flies an attack into the guns of [`guns_that_fire_only_at_aircraft_never_turn_a_ground_attack_back`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Flight {
    Sentinels,
    WithTalon,
    TalonAlone,
}

#[test]
fn guns_that_fire_only_at_aircraft_never_turn_a_ground_attack_back() {
    // Twelve East guns in contact with an attack on its way to East's
    // Foundry, short of their reach, worth more than the attack: Flak
    // Turrets cannot hit the seven Sentinels but can hit a Talon, and
    // Turrets can hit the Sentinels.
    for (kind, flight, difficulty, withdraws) in [
        (
            BuildingKind::FlakTurret,
            Flight::Sentinels,
            BotDifficulty::Standard,
            false,
        ),
        (
            BuildingKind::FlakTurret,
            Flight::WithTalon,
            BotDifficulty::Standard,
            false,
        ),
        (
            BuildingKind::FlakTurret,
            Flight::WithTalon,
            BotDifficulty::Prime,
            false,
        ),
        (
            BuildingKind::FlakTurret,
            Flight::TalonAlone,
            BotDifficulty::Standard,
            true,
        ),
        (
            BuildingKind::Turret,
            Flight::Sentinels,
            BotDifficulty::Standard,
            true,
        ),
    ] {
        let why = format!("{kind:?}, {flight:?}, {difficulty:?}");
        let mut scenario = advanced(difficulty, &[]);
        for y in 6..18 {
            scenario.buildings.push(building(1, kind, 30, y));
        }
        if flight != Flight::Sentinels {
            scenario.units.push(unit(0, UnitKind::Talon, 21, 13));
        }
        let mut state = scenario.build().unwrap();
        let (sentinels, mut missions) = under_way(
            &state,
            &serde_json::json!({"engage": {"focus": null, "progressed": 0}}),
            0,
        );
        let talon = (flight != Flight::Sentinels).then(|| at(&state, 21, 13));
        let mut members = if flight == Flight::TalonAlone {
            Vec::new()
        } else {
            sentinels.clone()
        };
        members.extend(talon);
        members.sort_unstable();
        missions["list"][0]["units"] = serde_json::json!(members);
        let on = PlayerCommand {
            player: PlayerId(0),
            command: Command::Hunt {
                units: members.clone(),
                goal: TilePos::new(42, 11),
                queue: false,
            },
        };
        advance_to(&mut state, 12, &[on]);
        let mut opponent = restaged(&scenario, &state, missions);
        let mut traces = Vec::new();
        let mut sent = Vec::new();
        while state.current_tick() < 1_200 {
            let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
            traces.extend(trace);
            sent.extend(commands.iter().map(|command| command.command.clone()));
            state.tick(&commands);
        }
        let seen = phases(&traces);
        assert_eq!(
            seen.contains(&Phase::Withdraw),
            withdraws,
            "{why}: {seen:?}"
        );
        if withdraws {
            continue;
        }
        assert!(
            sentinels
                .iter()
                .filter_map(|id| state.units().iter().find(|unit| unit.id == *id))
                .any(|unit| unit.tile().x > 31),
            "{why}: the army pressed past the line"
        );
        let Some(talon) = talon else {
            continue;
        };
        let homeward = |command: &&Command| matches!(command, Command::Run { units, goal, .. } if *units == [talon] && goal.x < 20);
        // Sent back while the army stands in the flak, it would only be
        // sent home again.
        assert_eq!(
            sent.iter().filter(homeward).count(),
            1,
            "{why}: the Talon is sent home alone, once"
        );
    }
}

#[test]
fn the_lowest_rung_attacks_piecemeal() {
    let mut scenario = doubled();
    scenario.players[0].bot_config = Some(rung(BotDifficulty::Scrapheap));
    let mut state = scenario.build().unwrap();
    let mut opponent = seat_with(&scenario, 0, rung(BotDifficulty::Scrapheap));
    let traces = play(&mut opponent, &mut state, 240, &[]);
    let attacks: Vec<MissionStatus> = traces
        .into_iter()
        .map(|trace| {
            trace
                .missions
                .into_iter()
                .filter(|mission| matches!(mission.kind, MissionKind::Attack { .. }))
                .collect::<Vec<_>>()
        })
        .max_by_key(Vec::len)
        .unwrap();
    let [first, second] = attacks[..] else {
        panic!("{attacks:?}");
    };
    assert_ne!(first.kind, second.kind, "each on its own target");
    assert!(
        (first.units + second.units) as usize <= WEST.len() + REAR.len(),
        "each takes only what its target needs"
    );
}

#[test]
fn an_attack_pulling_back_sends_no_reinforcements_after_it() {
    // Twelve East Sentinels in contact with seven attackers, short of their
    // aggro: clearly outweighed at any rung.
    let east: Vec<(UnitKind, i32, i32)> = (28..30)
        .flat_map(|x| (7..13).map(move |y| (UnitKind::Sentinel, x + i32::from(y % 2 == 0), y)))
        .collect();
    let mut scenario = advanced(BotDifficulty::Prime, &east);
    // Aggressive keeps only half the threat home, so some of West's army
    // is free to join.
    scenario.players[0].bot_config = Some(BotConfig::new(
        BotDifficulty::Prime,
        BotStance::Aggressive,
        11,
    ));
    let mut state = scenario.build().unwrap();
    let (members, missions) = under_way(
        &state,
        &serde_json::json!({"engage": {"focus": null, "progressed": 0}}),
        0,
    );
    advance_to(&mut state, 12, &[]);
    let mut opponent = restaged(&scenario, &state, missions);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let mission = attack(&trace.unwrap().missions).unwrap();
    assert_eq!(mission.phase, Phase::Withdraw, "premise: outweighed");
    let home: Vec<UnitId> = WEST.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    assert!(
        hunts(&commands)
            .into_iter()
            .chain(runs(&commands))
            .all(|(units, _)| units.iter().all(|id| !home.contains(id))),
        "{commands:?}"
    );
    assert_eq!(mission.units as usize, members.len());
}

#[test]
fn a_point_defender_goes_along_with_an_attack() {
    let mut scenario = armed(8, &[]);
    scenario.units.push(unit(0, UnitKind::Mantle, 10, 11));
    let state = scenario.build().unwrap();
    let mantle = at(&state, 10, 11);
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    let mission = attack(&trace.unwrap().missions).expect("premise: an attack forms");
    let [(sent, _)] = &hunts(&commands)[..] else {
        panic!("{commands:?}");
    };
    assert!(sent.contains(&mantle), "{sent:?}");
    assert_eq!(sent.len(), mission.units as usize);
}

#[test]
fn a_point_defender_that_drifts_is_sent_back_over_the_army() {
    let mut scenario = armed(8, &[]);
    scenario.units.push(unit(0, UnitKind::Mantle, 10, 11));
    let mut state = scenario.build().unwrap();
    let mantle = at(&state, 10, 11);
    let mut opponent = seat(&scenario, 0);
    let mut strayed = false;
    for _ in 0..3_000 {
        let (mut commands, _) = opponent.act_traced(&state, &mut OwnEvents::default());
        if let Some((_, goal)) = runs(&commands)
            .into_iter()
            .find(|(units, _)| units == &vec![mantle])
        {
            assert!(strayed, "the Mantle marches with the army it was sent with");
            assert!(
                state
                    .units()
                    .iter()
                    .any(|unit| unit.kind == UnitKind::Sentinel && unit.tile() == goal),
                "sent to a fighting member's tile, not {goal:?}"
            );
            return;
        }
        // The Mantle keeps the army's pace, so its drift is staged: once
        // the attack takes it, it is sent off to the south on its own.
        if !strayed
            && hunts(&commands)
                .iter()
                .any(|(units, _)| units.contains(&mantle))
        {
            commands.push(PlayerCommand {
                player: PlayerId(0),
                command: Command::Run {
                    units: vec![mantle],
                    goal: TilePos::new(10, 21),
                    queue: false,
                },
            });
            strayed = true;
        }
        state.tick(&commands);
    }
    panic!("the Mantle was never brought back over the army");
}

#[test]
fn point_defenders_go_home_once_their_attack_has_no_guns() {
    let mut scenario = armed(8, &[]);
    scenario.units.push(unit(0, UnitKind::Mantle, 10, 11));
    let mut state = scenario.build().unwrap();
    let mantle = at(&state, 10, 11);
    let mut opponent = seat(&scenario, 0);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    assert!(attack(&trace.unwrap().missions).is_some());
    let [(sent, _)] = &hunts(&commands)[..] else {
        panic!("{commands:?}");
    };
    state.tick(&commands);
    // Every gun the attack took falls at once.
    let mut doc = serde_json::to_value(&state).unwrap();
    doc["units"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["id"] == mantle.0 || !sent.iter().any(|id| entry["id"] == id.0));
    let mut state: State = serde_json::from_value(doc).unwrap();
    for _ in 0..200 {
        state.tick(&[]);
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        if let Some(trace) = trace {
            let home = runs(&commands)
                .into_iter()
                .any(|(units, _)| units.contains(&mantle));
            assert!(home, "{commands:?}");
            assert!(
                attack(&trace.missions).is_none_or(|mission| mission.units == 0),
                "the attack ends with its guns"
            );
            return;
        }
    }
    panic!("no decision followed");
}

#[test]
fn anti_heavy_units_join_an_attack() {
    let mut scenario = armed(8, &[]);
    scenario.units.extend([
        unit(0, UnitKind::Piledriver, 6, 11),
        unit(0, UnitKind::Piledriver, 8, 11),
    ]);
    let state = scenario.build().unwrap();
    let guns = [at(&state, 6, 11), at(&state, 8, 11)];
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let sent = hunts(&commands);
    assert_eq!(sent.len(), 1, "{commands:?}");
    assert!(guns.iter().all(|gun| sent[0].0.contains(gun)), "{sent:?}");
}

#[test]
fn an_engaged_army_whose_target_is_gone_moves_on_while_busy() {
    // Ten Sentinels at the empty site of an East Foundry they fought for, one
    // still walking, with the fight's progress fresh: only the target being
    // gone says the attack on it is over.
    let spots: Vec<(i32, i32)> = (3..=7).flat_map(|y| [(29, y), (32, y)]).collect();
    let mut scenario = armed(8, &[]);
    for (x, y) in &spots {
        scenario.units.push(unit(0, UnitKind::Sentinel, *x, *y));
    }
    let mut state = scenario.build().unwrap();
    let mut members: Vec<UnitId> = spots.iter().map(|(x, y)| at(&state, *x, *y)).collect();
    members.sort_unstable();
    advance_to(&mut state, 3_594, &[]);
    let walk = PlayerCommand {
        player: PlayerId(0),
        command: Command::Run {
            units: vec![members[0]],
            goal: TilePos::new(20, 5),
            queue: false,
        },
    };
    advance_to(&mut state, 3_600, &[walk]);
    let now = state.current_tick();
    let missions = serde_json::json!({
        "next": 1,
        "list": [{
            "id": 0,
            "task": {
                "task": "attack",
                "target": {"owner": 1, "building": "foundry", "anchor": {"x": 30, "y": 5}},
                "phase": {"engage": {"focus": null, "progressed": now - 6}},
            },
            "since": now - 6,
            "units": members,
            "goal": {"x": 30, "y": 7},
        }],
    });
    let mut opponent = restaged(&scenario, &state, missions);
    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let mission = attack(&trace.unwrap().missions).unwrap();
    assert_eq!(mission.phase, Phase::Travel, "{commands:?}");
    assert_eq!(mission.kind, east_start());
    assert!(
        commands.iter().any(|command| matches!(
            &command.command,
            Command::Hunt { units, .. } if *units == members
        )),
        "the whole army hunts on: {commands:?}"
    );
}

#[test]
fn a_front_outweighed_falls_back_onto_the_army() {
    // Two Sentinels in contact with four East Sentinels, six more of the
    // attack far behind: the two alone would lose, the eight together win.
    // The two fall back onto the six rather than fight alone or turn the
    // army home, and the six come on. With all eight there it fights on; with
    // the two alone, or with only anti-air behind them, the attack turns
    // home.
    let front = [(30, 11), (30, 12)];
    let behind = [(14, 3), (15, 3), (16, 3), (14, 4), (15, 4), (16, 4)];
    let near = [(29, 10), (29, 11), (29, 12), (28, 10), (28, 11), (28, 12)];
    let decide_at = |rest: &[(i32, i32)], escort: UnitKind, difficulty: BotDifficulty| {
        let mut scenario = field();
        for (index, (x, y)) in front.iter().chain(rest).enumerate() {
            let kind = if index < front.len() {
                UnitKind::Sentinel
            } else {
                escort
            };
            scenario.units.push(unit(0, kind, *x, *y));
        }
        for (x, y) in [(33, 10), (33, 11), (33, 12), (34, 11)] {
            scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
        }
        scenario.players[0].bot_config = Some(rung(difficulty));
        let state = scenario.build().unwrap();
        let mut members: Vec<UnitId> = front
            .iter()
            .chain(rest)
            .map(|(x, y)| at(&state, *x, *y))
            .collect();
        members.sort_unstable();
        let mut ahead: Vec<UnitId> = front.iter().map(|(x, y)| at(&state, *x, *y)).collect();
        ahead.sort_unstable();
        let mut body: Vec<UnitId> = rest.iter().map(|(x, y)| at(&state, *x, *y)).collect();
        body.sort_unstable();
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
        let mut opponent = restaged(&scenario, &state, missions);
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let withdraws = trace
            .unwrap()
            .missions
            .iter()
            .any(|mission| mission.phase == Phase::Withdraw);
        let falls_back = runs(&commands)
            .iter()
            .any(|(units, goal)| *units == ahead && goal.x < 20);
        // Back with the army, the front goes on with it, and no focus order
        // turns it around first.
        let rejoins = commands.iter().any(|command| {
            matches!(&command.command, Command::Hunt { units, queue: true, .. } if *units == ahead)
        });
        let refocused = commands.iter().any(|command| {
            matches!(&command.command, Command::Attack { units, .. } if units.iter().any(|id| ahead.contains(id)))
        });
        let comes_on = hunts(&commands)
            .iter()
            .any(|(units, _)| !body.is_empty() && *units == body);
        (withdraws, falls_back && rejoins && !refocused, comes_on)
    };
    let decide = |rest: &[(i32, i32)], escort: UnitKind| {
        let (withdraws, falls_back, _) = decide_at(rest, escort, BotDifficulty::Prime);
        (withdraws, falls_back)
    };
    let sentinel = UnitKind::Sentinel;
    assert_eq!(
        decide(&near, sentinel),
        (false, false),
        "all eight fight on"
    );
    assert_eq!(
        decide(&behind, sentinel),
        (false, true),
        "the front falls back"
    );
    assert!(decide(&[], sentinel).0, "alone, the attack turns home");
    // Escorts that hit only aircraft hold no ground fight.
    assert!(
        decide(&behind, UnitKind::Flakhound).0,
        "with only anti-air behind, the attack turns home"
    );
    assert_eq!(
        decide_at(&behind, sentinel, BotDifficulty::Prime),
        (false, true, true),
        "the six come on"
    );
}

#[test]
fn breachers_on_their_way_answer_no_guns_at_the_front() {
    // Two Sentinels in contact with two East Sentinels and two Turrets, the
    // rest of the attack far behind with a Maw: the Maw would smash the
    // Turrets once there, but on its way it answers nothing, so the front
    // falls back onto the army. With the Maw beside the front, it answers
    // them and the front fights on.
    let front = [(30, 11), (30, 12)];
    let behind = [(14, 3), (15, 3), (14, 7), (15, 7)];
    let falls_back = |maw: (i32, i32)| {
        let mut scenario = field();
        for (x, y) in front.iter().chain(&behind) {
            scenario.units.push(unit(0, UnitKind::Sentinel, *x, *y));
        }
        scenario.units.push(unit(0, UnitKind::Maw, maw.0, maw.1));
        for (x, y) in [(33, 11), (33, 12)] {
            scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
        }
        for (x, y) in [(32, 10), (32, 13)] {
            scenario
                .buildings
                .push(building(1, BuildingKind::Turret, x, y));
        }
        scenario.players[0].bot_config = Some(rung(BotDifficulty::Prime));
        let state = scenario.build().unwrap();
        let mut members: Vec<UnitId> = front
            .iter()
            .chain(&behind)
            .chain([&maw])
            .map(|(x, y)| at(&state, *x, *y))
            .collect();
        members.sort_unstable();
        let mut ahead: Vec<UnitId> = front.iter().map(|(x, y)| at(&state, *x, *y)).collect();
        ahead.sort_unstable();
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
        let mut state = state;
        advance_to(
            &mut state,
            crate::decision_interval(BotDifficulty::Prime),
            &[],
        );
        let mut opponent = restaged(&scenario, &state, missions);
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let withdraws = trace
            .unwrap()
            .missions
            .iter()
            .any(|mission| mission.phase == Phase::Withdraw);
        assert!(!withdraws, "the whole army is not outweighed");
        runs(&commands).iter().any(|(units, _)| *units == ahead)
    };
    assert!(
        !falls_back((27, 11)),
        "premise: beside the front, it fights on"
    );
    assert!(falls_back((14, 5)), "on its way, it answers nothing");
}

/// [`armed`] with `west` Sentinels at tick 9,600, and West's checkpoint
/// restored with `east` East Sentinels remembered by East's base just now,
/// `waiting` as the attack clock, at `difficulty`.
fn waits_against(
    scenario: &Scenario,
    state: &State,
    east: u32,
    (waiting, difficulty): (Option<u64>, BotDifficulty),
) -> Opponent {
    let now = state.current_tick();
    let mut scenario = scenario.clone();
    scenario.players[0].bot_config = Some(rung(difficulty));
    let scenario = &scenario;
    restored_with(
        &seat_with(scenario, 0, rung(difficulty)),
        scenario,
        state,
        |json| {
            json["memory"]["units"] = remembered((0..east).map(|index: u32| {
                let tile = TilePos::new(41, 8 + i32::try_from(index).unwrap());
                (1_000 + index, UnitKind::Sentinel, tile, now)
            }));
            json["memory"]["census"] = counted(&json["memory"]["units"]);
            json["missions"]["waiting"] = wait(waiting);
        },
    )
}

fn launches(mut opponent: Opponent, state: &State) -> bool {
    let trace = opponent.act_traced(state, &mut OwnEvents::default()).1;
    attack(&trace.unwrap().missions).is_some()
}

#[test]
fn the_top_rung_commits_on_a_smaller_edge() {
    // Eight Sentinels against five known: half again their worth, short of
    // the twice Veteran asks.
    let scenario = armed(8, &[]);
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 9_600, &[]);
    let at = |difficulty| waits_against(&scenario, &state, 5, (None, difficulty));
    assert!(launches(at(BotDifficulty::Prime), &state));
    assert!(!launches(at(BotDifficulty::Veteran), &state));
}

#[test]
fn an_enemy_out_building_the_seat_shortens_its_wait() {
    // Eight Sentinels against six known, a third over them: short of every
    // margin until a wait lowers it. After a minute, a seat that sees East
    // holding three Foundries to its one has earned a step at Prime, which
    // reads that lead whole; without the lead, or at Veteran, it has not.
    let launch = |lead: bool, difficulty| {
        let mut scenario = armed(8, &[]);
        scenario.units.push(unit(0, UnitKind::Surveyor, 37, 11));
        if lead {
            scenario.buildings.extend([
                building(1, BuildingKind::Foundry, 40, 4),
                building(1, BuildingKind::Foundry, 40, 18),
            ]);
        }
        let mut state = scenario.build().unwrap();
        advance_to(&mut state, 9_600, &[]);
        let since = state.current_tick() - 1_200;
        launches(
            waits_against(&scenario, &state, 6, (Some(since), difficulty)),
            &state,
        )
    };
    assert!(launch(true, BotDifficulty::Prime), "Prime reads the lead");
    assert!(!launch(false, BotDifficulty::Prime), "no lead, no step yet");
    assert!(
        !launch(true, BotDifficulty::Veteran),
        "Veteran reads half of it"
    );
}

#[test]
fn an_attack_keeps_its_earned_margin_through_its_fight_until_it_withdraws() {
    // Every West Sentinel is in the attack, out in the middle, and the
    // Foundry is busy, so only the attack itself keeps the clock: regrouping
    // it does, withdrawing it does not.
    let mut scenario = field();
    for (x, y) in GARRISON {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
    for &(x, y) in &WEST {
        scenario.units.push(unit(0, UnitKind::Sentinel, x + 16, y));
    }
    scenario.players[0].scrap = 500;
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 9_600, &[]);
    let foundry = foundries(&state, PlayerId(0))[0];
    state.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Train {
            building: foundry,
            kind: UnitKind::Harvester,
        },
    }]);
    let probe = seat(&scenario, 0);
    while !probe.decision_due(&state) {
        state.tick(&[]);
    }
    let members: Vec<UnitId> = WEST.iter().map(|&(x, y)| at(&state, x + 16, y)).collect();
    let clock = |phase: &str| {
        let mut opponent = restored_with(&probe, &scenario, &state, |json| {
            json["missions"] = serde_json::json!({
                "next": 1,
                "list": [{
                    "id": 0,
                    "task": {
                        "task": "attack",
                        "target": {"owner": 1, "building": "foundry", "anchor": {"x": 43, "y": 11}},
                        "phase": phase,
                    },
                    "since": state.current_tick(),
                    "units": members,
                    "goal": {"x": 11, "y": 11},
                }],
                "waiting": wait(Some(0)),
            });
        });
        opponent.act(&state, &mut OwnEvents::default());
        serde_json::to_value(opponent.checkpoint()).unwrap()["missions"]["waiting"]["since"].clone()
    };
    assert_eq!(clock("recover"), serde_json::json!(0));
    assert_eq!(clock("withdraw"), serde_json::Value::Null);
}

#[test]
fn the_top_rung_withdraws_with_the_guns_that_fire_on_the_move_firing() {
    // Two Sentinels and a Bombard in contact with eight East Sentinels are
    // outweighed and turn home. At the top rung the Sentinels, whose
    // turrets fire as they go, advance home, and the braced Bombard runs;
    // a lower rung runs them all. No focus order turns one round first.
    let withdrawal = |difficulty: BotDifficulty| {
        let mut scenario = field();
        for (kind, x, y) in [
            (UnitKind::Sentinel, 30, 11),
            (UnitKind::Sentinel, 30, 12),
            (UnitKind::Bombard, 29, 11),
        ] {
            scenario.units.push(unit(0, kind, x, y));
        }
        for (x, y) in [
            (33, 10),
            (33, 11),
            (33, 12),
            (34, 10),
            (34, 11),
            (34, 12),
            (35, 11),
            (35, 12),
        ] {
            scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
        }
        scenario.players[0].bot_config = Some(rung(difficulty));
        let state = scenario.build().unwrap();
        let sentinels = {
            let mut ids = vec![at(&state, 30, 11), at(&state, 30, 12)];
            ids.sort_unstable();
            ids
        };
        let bombard = at(&state, 29, 11);
        let mut members = sentinels.clone();
        members.push(bombard);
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
        let mut opponent = restaged(&scenario, &state, missions);
        let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
        let withdrew = trace
            .unwrap()
            .missions
            .iter()
            .any(|mission| mission.phase == Phase::Withdraw);
        (commands, withdrew, sentinels, bombard)
    };
    let (commands, withdrew, sentinels, bombard) = withdrawal(BotDifficulty::Prime);
    assert!(withdrew, "premise: outweighed, it turns home");
    let home = |goal: &TilePos| goal.x < 20;
    assert!(
        advances(&commands)
            .iter()
            .any(|(units, goal)| *units == sentinels && home(goal)),
        "{commands:?}"
    );
    assert!(
        runs(&commands)
            .iter()
            .any(|(units, goal)| *units == [bombard] && home(goal)),
        "{commands:?}"
    );
    assert!(
        attacks(&commands).iter().all(|(units, _)| units
            .iter()
            .all(|id| !sentinels.contains(id) && *id != bombard)),
        "{commands:?}"
    );
    let (commands, withdrew, ..) = withdrawal(BotDifficulty::Veteran);
    assert!(withdrew, "premise: Veteran turns home too");
    assert!(advances(&commands).is_empty(), "{commands:?}");
    assert!(
        runs(&commands)
            .iter()
            .any(|(units, goal)| units.len() == 3 && home(goal)),
        "{commands:?}"
    );
}

/// A saved wait since `since`, at the largest margin a rung asks, so the
/// wait alone sets what it has earned.
pub(super) fn wait(since: Option<u64>) -> serde_json::Value {
    since.map_or(
        serde_json::Value::Null,
        |since| serde_json::json!({"since": since, "margin": 2_500}),
    )
}

#[test]
fn the_lowest_rung_attacks_recklessly_more_often_than_salvage() {
    // Seven West Sentinels and four East ones in sight, out of reach:
    // Standard waits them out. Salvage, misjudging within its spread,
    // sometimes goes; Scrapheap, wanting barely an edge and misjudging
    // wider, goes more often.
    let east: Vec<(UnitKind, i32, i32)> = (8..12).map(|y| (UnitKind::Sentinel, 15, y)).collect();
    let scenario = armed(7, &east);
    let state = scenario.build().unwrap();
    let launched = |difficulty: BotDifficulty| {
        (0..20)
            .filter(|seed| {
                let config = BotConfig::new(difficulty, BotStance::Balanced, *seed);
                let (_, trace) =
                    seat_with(&scenario, 0, config).act_traced(&state, &mut OwnEvents::default());
                attack(&trace.unwrap().missions).is_some()
            })
            .count()
    };
    assert_eq!(launched(BotDifficulty::Standard), 0, "premise");
    let (salvage, scrapheap) = (
        launched(BotDifficulty::Salvage),
        launched(BotDifficulty::Scrapheap),
    );
    assert!(scrapheap > salvage, "{salvage} {scrapheap}");
}
