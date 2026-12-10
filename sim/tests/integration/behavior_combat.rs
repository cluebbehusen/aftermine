//! Combat: engagement, retaliation, cover, matchups — behavior suite, public API only.

use crate::common;
use aftermine_sim::scenario::ScenarioMode;

use aftermine_sim::scenario::BuildingSpec;
use aftermine_sim::{BuildingKind, Event, Order, Scenario, Target, UnitId, UnitKind};
use chassis::fx::Fx;
use chassis::grid::TilePos;
use std::collections::BTreeSet;

use common::*;

#[test]
fn turn_limited_weapons_align_before_firing_and_resume_identically() {
    for kind in [
        UnitKind::Breaker,
        UnitKind::Avalanche,
        UnitKind::Buzzard,
        UnitKind::Bombard,
    ] {
        let target_x = if kind == UnitKind::Avalanche { 13 } else { 9 };
        let rate = kind.ground_turn_rate().max(kind.stats().turret_turn_rate);
        let mut scenario = open_arena_with(
            26,
            18,
            vec![unit(0, kind, 6, 8), unit(0, UnitKind::Kestrel, 12, 6)],
            |_| {},
        );
        scenario
            .buildings
            .push(common::building(1, BuildingKind::Fabricator, target_x, 8));
        let mut state = scenario.build().unwrap();
        let mut document = serde_json::to_value(&state).unwrap();
        document["units"][0]["heading"] = serde_json::json!(128);
        state = serde_json::from_value(document).unwrap();
        let id = state.units()[0].id;
        let target = building_id(&state, |building| building.kind == BuildingKind::Fabricator);
        let initial = state.unit(id).unwrap().pos;
        assert_eq!(state.unit(id).unwrap().heading, 128);
        let mut previous = 128u8;
        let mut shot_tick = None;
        let mut resumed = None;
        for tick in 0..60 {
            let commands = if tick == 0 {
                vec![cmd(0, orders::attack([id], Target::Building(target)))]
            } else {
                vec![]
            };
            let report = state.tick(&commands);
            if let Some(copy) = resumed.as_mut() {
                let copy: &mut aftermine_sim::State = copy;
                assert_eq!(copy.tick(&commands).events, report.events);
                assert_eq!(copy.hash(), state.hash());
            }
            if tick == 12 {
                resumed = Some(
                    serde_json::from_slice::<aftermine_sim::State>(
                        &serde_json::to_vec(&state).unwrap(),
                    )
                    .unwrap(),
                );
            }
            let unit = state.unit(id).unwrap();
            assert_eq!(
                unit.pos, initial,
                "turning must not chase an in-range target"
            );
            assert!(
                unit.heading
                    .wrapping_sub(previous)
                    .cast_signed()
                    .unsigned_abs()
                    <= rate
            );
            previous = unit.heading;
            let fired = report.events.iter().any(|event| match event {
                Event::AttackHit { attacker, .. } => *attacker == id,
                Event::ShellLaunched { shooter, .. } => *shooter == Target::Unit(id),
                _ => false,
            });
            if fired {
                assert!(unit.heading.cast_signed().unsigned_abs() <= 2);
                if kind == UnitKind::Avalanche {
                    assert_eq!(
                        state.shells()[0].kind,
                        aftermine_sim::ProjectileKind::Missile
                    );
                    let document = serde_json::to_value(&state).unwrap();
                    let restored: aftermine_sim::State =
                        serde_json::from_value(document.clone()).unwrap();
                    assert_eq!(restored.hash(), state.hash());
                    let mut orphaned = document;
                    orphaned["units"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|unit| unit["id"] != serde_json::json!(id));
                    let restored: aftermine_sim::State = serde_json::from_value(orphaned).unwrap();
                    assert_eq!(
                        restored.shells()[0].kind,
                        aftermine_sim::ProjectileKind::Missile
                    );
                }
                shot_tick = Some(tick);
                break;
            }
            assert_eq!(unit.cooldowns[0], 0, "turning must not consume the shot");
        }
        let deployment = if kind == UnitKind::Bombard {
            u32::from(
                aftermine_sim::UnitKind::Bombard
                    .stats()
                    .brace
                    .expect("the bombard braces")
                    .deploy_ticks,
            )
        } else {
            0
        };
        assert_eq!(
            shot_tick,
            Some(126u32.div_ceil(u32::from(rate)) - 1 + deployment)
        );
    }
}

#[test]
fn bombard_retracts_before_retargeting_or_moving_and_resumes_mid_deployment() {
    let mut scenario = open_arena_with(28, 24, vec![unit(0, UnitKind::Bombard, 8, 10)], |_| {});
    for (x, y) in [(11, 10), (7, 7)] {
        scenario
            .buildings
            .push(common::building(1, BuildingKind::Fabricator, x, y));
    }
    let mut state = scenario.build().unwrap();
    let id = state.units()[0].id;
    let targets: Vec<_> = state
        .buildings()
        .iter()
        .filter(|b| b.kind == BuildingKind::Fabricator)
        .map(|b| b.id)
        .collect();
    face_target(&mut state, id, Target::Building(targets[0]));
    let fire = |target| cmd(0, orders::attack([id], Target::Building(target)));
    let fired = |events: &[Event]| {
        events.iter().any(
            |e| matches!(e, Event::ShellLaunched { shooter, .. } if *shooter == Target::Unit(id)),
        )
    };
    for tick in 0..6 {
        let commands = if tick == 0 {
            vec![fire(targets[0])]
        } else {
            vec![]
        };
        let report = state.tick(&commands);
        assert!(!fired(&report.events));
        assert_eq!(state.unit(id).unwrap().heading, 0);
        assert_eq!(state.unit(id).unwrap().braces(), tick + 1);
    }
    let document = serde_json::to_value(&state).unwrap();
    let mut resumed: aftermine_sim::State = serde_json::from_value(document.clone()).unwrap();
    let mut forged = document;
    forged["units"][0]["motor"] = serde_json::json!({"motor": "braced", "ticks": 13});
    assert!(
        serde_json::from_value::<aftermine_sim::State>(forged)
            .unwrap_err()
            .to_string()
            .contains("invalid braced stance")
    );
    for tick in 6..12 {
        let report = state.tick(&[]);
        assert_eq!(report.events, resumed.tick(&[]).events);
        assert_eq!(state.hash(), resumed.hash());
        assert_eq!(fired(&report.events), tick == 11);
        assert_eq!(state.unit(id).unwrap().heading, 0);
    }
    let planted = state.unit(id).unwrap().pos;
    let mut moving = state.clone();
    for tick in 0..12 {
        let commands = if tick == 0 {
            vec![fire(targets[1])]
        } else {
            vec![]
        };
        let report = state.tick(&commands);
        assert!(!fired(&report.events));
        assert_eq!(state.unit(id).unwrap().pos, planted);
        let u = state.unit(id).unwrap();
        if tick < 11 {
            assert_eq!(
                u.heading, 0,
                "recoil and retraction must finish before turning"
            );
        } else {
            assert_ne!(u.heading, 0);
            assert_eq!(u.braces(), 0);
        }
    }
    for tick in 0..12 {
        let commands = if tick == 0 {
            vec![cmd(0, orders::run([id], TilePos::new(16, 10)))]
        } else {
            vec![]
        };
        moving.tick(&commands);
        let u = moving.unit(id).unwrap();
        if tick < 10 {
            assert_eq!(
                u.pos, planted,
                "spades must leave the ground before translation"
            );
        } else {
            assert_eq!(u.braces(), 0);
            assert!(u.pos.x > planted.x);
        }
    }
    for _ in 0..100 {
        let before = state.unit(id).unwrap().heading;
        let report = state.tick(&[]);
        let u = state.unit(id).unwrap();
        if u.braces() > 0 {
            assert_eq!(u.heading, before);
        }
        if fired(&report.events) {
            assert_eq!(
                u.braces(),
                aftermine_sim::UnitKind::Bombard
                    .stats()
                    .brace
                    .expect("the bombard braces")
                    .deploy_ticks
            );
            return;
        }
    }
    panic!("retargeted Bombard never finished its new firing stance");
}

#[test]
fn bombard_cannot_fire_unbraced_advance_potshots() {
    let mut scenario = open_arena_with(28, 18, vec![unit(0, UnitKind::Bombard, 8, 8)], |_| {});
    scenario
        .buildings
        .push(common::building(1, BuildingKind::Fabricator, 11, 8));
    let mut state = scenario.build().unwrap();
    let id = state.units()[0].id;
    let start = state.unit(id).unwrap().pos;
    for tick in 0..30 {
        let commands = if tick == 0 {
            vec![cmd(0, orders::advance([id], TilePos::new(8, 14)))]
        } else {
            vec![]
        };
        let report = state.tick(&commands);
        assert!(
            !report
                .events
                .iter()
                .any(|e| matches!(e, Event::ShellLaunched { .. }))
        );
        assert_eq!(state.unit(id).unwrap().braces(), 0);
    }
    assert!(state.unit(id).unwrap().pos.y > start.y);
}

#[test]
fn buzzard_tracks_a_new_target_during_reload_without_spending_another_shot() {
    let mut scenario = open_arena_with(26, 18, vec![unit(0, UnitKind::Buzzard, 6, 8)], |_| {});
    for (x, y) in [(9, 8), (5, 5)] {
        scenario
            .buildings
            .push(common::building(1, BuildingKind::Fabricator, x, y));
    }
    let mut state = scenario.build().unwrap();
    let id = state.units()[0].id;
    let targets: Vec<_> = state
        .buildings()
        .iter()
        .filter(|b| b.kind == BuildingKind::Fabricator)
        .map(|b| b.id)
        .collect();
    let attack = |target| cmd(0, orders::attack([id], Target::Building(target)));
    let mut fired = false;
    for tick in 0..30 {
        let report = state.tick(&if tick == 0 {
            vec![attack(targets[0])]
        } else {
            vec![]
        });
        if report
            .events
            .iter()
            .any(|e| matches!(e, Event::AttackHit { attacker, .. } if *attacker == id))
        {
            fired = true;
            break;
        }
    }
    assert!(fired);
    let previous = state.unit(id).unwrap().heading;
    let cooldown = state.unit(id).unwrap().cooldowns[0];
    let report = state.tick(&[attack(targets[1])]);
    let unit = state.unit(id).unwrap();
    assert_ne!(
        unit.heading, previous,
        "reload must not freeze target tracking"
    );
    assert_eq!(unit.cooldowns[0], cooldown - 1);
    assert!(
        !report
            .events
            .iter()
            .any(|e| matches!(e, Event::AttackHit { attacker, .. } if *attacker == id))
    );
    for _ in 0..12 {
        state.tick(&[]);
    }
    assert_eq!(state.unit(id).unwrap().heading, 192);
    assert_eq!(state.unit(id).unwrap().cooldowns[0], cooldown - 13);
}

#[test]
fn advancing_buzzard_traverses_independently_and_does_not_track_hidden_charges() {
    for target_kind in [BuildingKind::Fabricator, BuildingKind::ScuttleCharge] {
        let mut scenario = open_arena_with(26, 20, vec![unit(0, UnitKind::Buzzard, 7, 8)], |_| {});
        scenario
            .buildings
            .push(common::building(1, target_kind, 9, 8));
        let mut state = scenario.build().unwrap();
        let id = state.units()[0].id;
        let initial = state.unit(id).unwrap().pos;
        let spawned = state.unit(id).unwrap().heading;
        let mut previous = spawned;
        let mut fired = false;
        let mut firing_heading = None;
        for tick in 0..20 {
            let report = state.tick(&if tick == 0 {
                vec![cmd(0, orders::advance([id], TilePos::new(7, 17)))]
            } else {
                vec![]
            });
            let unit = state.unit(id).unwrap();
            assert_eq!(unit.pos.x, initial.x);
            assert!(unit.pos.y > initial.y);
            assert!(matches!(unit.order, Order::Advance { .. }));
            assert!(
                unit.heading
                    .wrapping_sub(previous)
                    .cast_signed()
                    .unsigned_abs()
                    <= 6
            );
            previous = unit.heading;
            let shot = report
                .events
                .iter()
                .any(|e| matches!(e, Event::AttackHit { attacker, .. } if *attacker == id));
            if shot {
                firing_heading = Some(unit.heading);
                fired = true;
            }
            if target_kind == BuildingKind::ScuttleCharge {
                assert_eq!(
                    unit.heading, spawned,
                    "hidden charge must not steer the turret"
                );
                assert_eq!(unit.cooldowns[0], 0);
            }
        }
        assert_eq!(fired, target_kind == BuildingKind::Fabricator);
        if let Some(heading) = firing_heading {
            assert_ne!(
                state.unit(id).unwrap().heading,
                heading,
                "an advancing turret must continue tracking during cooldown"
            );
        }
    }
}

#[test]
fn advancing_heavy_units_keep_moving_but_cannot_fire_before_alignment() {
    for kind in [UnitKind::Breaker, UnitKind::Avalanche] {
        let target_x = if kind == UnitKind::Breaker { 10 } else { 14 };
        let scenario = open_arena_with(
            28,
            18,
            vec![
                unit(0, kind, 6, 8),
                unit(0, UnitKind::Kestrel, 12, 6),
                unit(1, UnitKind::Harvester, target_x, 8),
            ],
            |_| {},
        );
        let mut state = scenario.build().unwrap();
        let id = state.units()[0].id;
        let initial = state.unit(id).unwrap().pos;
        let mut fired = false;
        for tick in 0..90 {
            let previous = state.unit(id).unwrap().heading;
            let commands = if tick == 0 {
                vec![cmd(0, orders::advance([id], TilePos::new(22, 8)))]
            } else {
                vec![]
            };
            let report = state.tick(&commands);
            let heavy = state.unit(id).unwrap();
            assert!(
                heavy
                    .heading
                    .wrapping_sub(previous)
                    .cast_signed()
                    .unsigned_abs()
                    <= kind.ground_turn_rate()
            );
            assert!(matches!(heavy.order, Order::Advance { .. }));
            fired = report.events.iter().any(|event| match event {
                Event::AttackHit { attacker, .. } => *attacker == id,
                Event::ShellLaunched { shooter, .. } => *shooter == Target::Unit(id),
                _ => false,
            });
            if fired {
                assert!(tick > 0, "advance must not bypass initial weapon alignment");
                assert!(previous.cast_signed().unsigned_abs() <= 2);
                assert!(heavy.pos.x > initial.x, "firing must retain the advance");
                break;
            }
            assert_eq!(heavy.cooldowns[0], 0);
        }
        assert!(fired, "{kind:?} must take its available forward shot");
    }
}

#[test]
fn attack_command_kills_and_reports() {
    let mut state = arena(vec![
        unit(0, UnitKind::Sentinel, 4, 6),
        unit(1, UnitKind::Harvester, 6, 6),
    ])
    .build()
    .unwrap();
    let (attacker, victim) = (state.units()[0].id, state.units()[1].id);
    // The first hit can land on the command tick itself, so keep its events.
    let mut events = state
        .tick(&[cmd(0, orders::attack([attacker], Target::Unit(victim)))])
        .events;
    // 60 hp / 10 damage at 1 hit per second → 6 hits, ~101 ticks + travel.
    events.extend(run_until(&mut state, 200, |s, _| s.unit(victim).is_none()));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::UnitDied { unit, .. } if *unit == victim))
    );
    assert!(
        events
            .iter()
            .filter(|e| matches!(e, Event::AttackHit { .. }))
            .count()
            >= 6
    );
}

#[test]
fn avalanche_backs_out_of_its_dead_zone_before_firing() {
    let scenario = Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "avalanche-dead-zone".into(),
        map: vec![
            "########################".into(),
            "#1.....................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#...................2..#".into(),
            "#......................#".into(),
            "########################".into(),
        ],
        players: arena(vec![]).players,
        units: vec![unit(0, UnitKind::Avalanche, 10, 5)],
        buildings: vec![BuildingSpec {
            player: 1,
            kind: BuildingKind::Fabricator,
            x: 12,
            y: 4,
        }],
        meta: None,
    };
    let mut state = scenario.build().unwrap();
    let avalanche = state.units()[0].id;
    let target = building_id(&state, |building| building.kind == BuildingKind::Fabricator);
    let initial_pos = state.unit(avalanche).unwrap().pos;
    let initial_distance = initial_pos.dist(
        state
            .building(target)
            .unwrap()
            .closest_point_to(initial_pos),
    );

    let mut events = state
        .tick(&[cmd(
            0,
            orders::attack([avalanche], Target::Building(target)),
        )])
        .events;
    events.extend(run_until(&mut state, 500, |_, events| {
        events.iter().any(|event| {
            matches!(
                event,
                Event::ShellLaunched {
                    shooter: Target::Unit(id),
                    ..
                } if *id == avalanche
            )
        })
    }));

    let fired = events.iter().find_map(|event| match event {
        Event::ShellLaunched {
            shooter: Target::Unit(id),
            from,
            to,
            ..
        } if *id == avalanche => Some((*from, *to)),
        _ => None,
    });
    let (from, to) = fired.expect("the Avalanche must escape its dead zone and fire");
    let weapon = UnitKind::Avalanche.stats().weapons[0];
    assert!(
        from.dist_sq(to) >= weapon.minimum_range * weapon.minimum_range,
        "the Avalanche fired inside its dead zone"
    );
    assert!(
        initial_distance < weapon.minimum_range,
        "test premise: the target starts inside the dead zone"
    );
    assert!(
        from.dist(state.building(target).unwrap().closest_point_to(from)) > initial_distance,
        "the Avalanche must open distance instead of closing on the target"
    );
}

#[test]
fn mirrored_avalanches_back_out_to_mirrored_stands() {
    // Backing away from a Reclaimer inside its dead zone, the Avalanche has
    // two equally near stands in one tile, either side of its line to the
    // Reclaimer. After a half turn it must choose the half-turned one.
    let (width, height) = (30, 22);
    let stand = |rotated: bool| {
        let (me, them) = if rotated { (1, 0) } else { (0, 1) };
        let at = |x: i32, y: i32| {
            if rotated {
                (width - 1 - x, height - 1 - y)
            } else {
                (x, y)
            }
        };
        let (ux, uy) = at(10, 10);
        let (bx, by) = at(12, 10);
        let mut scenario = open_arena(30, 22, vec![unit(me, UnitKind::Avalanche, ux, uy)]);
        scenario.buildings = vec![common::building(them, BuildingKind::Reclaimer, bx, by)];
        let mut state = scenario.build().unwrap();
        let avalanche = state.units()[0].id;
        let target = building_id(&state, |b| b.kind == BuildingKind::Reclaimer);
        state.tick(&[cmd(
            me,
            orders::attack([avalanche], Target::Building(target)),
        )]);
        let path = state.unit(avalanche).unwrap().path.clone();
        path.and_then(|path| path.final_point)
            .expect("it set out for a firing stand")
    };
    let centre = chassis::fx::Vec2Fx::new(
        chassis::fx::Fx::from_num(width),
        chassis::fx::Fx::from_num(height),
    );
    assert_eq!(stand(true), centre - stand(false));
}

#[test]
fn hunt_engages_on_the_way_then_resumes() {
    // A wider arena than `arena()`: the enemy Foundry must sit outside
    // aggro range of the march route, or the marcher will (correctly)
    // besiege it instead of arriving.
    let scenario = Scenario {
        players: players(200),
        ..open_arena(
            20,
            12,
            vec![
                unit(0, UnitKind::Sentinel, 2, 4),
                unit(1, UnitKind::Harvester, 8, 6),
            ],
        )
    };
    let mut state = scenario.build().unwrap();
    let (marcher, bystander) = (state.units()[0].id, state.units()[1].id);
    // The bystander starts outside aggro (~5.7 tiles) but sits ~2 tiles off
    // the route: the marcher must engage mid-march, kill it, then still
    // arrive and stand down.
    let goal = TilePos::new(12, 4);
    state.tick(&[cmd(0, orders::hunt([marcher], goal))]);
    run_until(&mut state, 400, |s, _| s.unit(bystander).is_none());
    run_until(&mut state, 400, |s, _| {
        let u = s.unit(marcher).unwrap();
        u.tile() == goal && u.order == Order::Idle
    });
}

#[test]
fn hunt_with_only_harvesters_degrades_to_move() {
    let mut state = arena(vec![unit(0, UnitKind::Harvester, 4, 2)])
        .build()
        .unwrap();
    let mover = state.units()[0].id;
    let goal = TilePos::new(10, 2);
    state.tick(&[cmd(0, orders::hunt([mover], goal))]);
    assert!(matches!(
        state.unit(mover).unwrap().order,
        Order::Run { .. }
    ));
    run_until(&mut state, 200, |s, _| {
        s.unit(mover).unwrap().tile() == goal
    });
}

#[test]
fn unqueued_advance_replaces_an_acquired_attack_on_the_command_tick() {
    let mut state = open_arena(
        22,
        12,
        vec![
            unit(0, UnitKind::Sentinel, 4, 4),
            unit(1, UnitKind::Harvester, 6, 4),
        ],
    )
    .build()
    .unwrap();
    let (mover, target) = (state.units()[0].id, state.units()[1].id);

    state.tick(&[]);
    assert_eq!(
        state.unit(mover).unwrap().order,
        Order::Attack {
            pursue: false,
            target: state
                .attack_objective(
                    state.unit(mover).unwrap().player,
                    Target::Unit(target).into()
                )
                .unwrap(),
            resume: None,
        },
        "test premise: idle acquisition installed a chase"
    );

    let goal = TilePos::new(16, 4);
    state.tick(&[cmd(0, orders::advance([mover], goal))]);

    let mover = state.unit(mover).unwrap();
    assert_eq!(commanded(mover.order), Order::Advance { goal: goal.into() });
    assert!(
        mover.path.is_some(),
        "the replacement starts routing immediately"
    );
    assert!(mover.queue.is_empty());
}

#[test]
fn advance_moves_and_fires_without_replacing_its_route() {
    let mut state = open_arena(
        20,
        12,
        vec![
            unit(0, UnitKind::Sentinel, 4, 4),
            unit(1, UnitKind::Harvester, 6, 4),
        ],
    )
    .build()
    .unwrap();
    let (mover, target) = (state.units()[0].id, state.units()[1].id);
    face_target(&mut state, mover, Target::Unit(target));
    let before_pos = state.unit(mover).unwrap().pos;
    let before_hp = state.unit(target).unwrap().hp;
    let goal = TilePos::new(14, 4);

    let report = state.tick(&[cmd(0, orders::advance([mover], goal))]);

    let mover = state.unit(mover).unwrap();
    assert!(mover.pos != before_pos, "the shot must not stop movement");
    assert_eq!(commanded(mover.order), Order::Advance { goal: goal.into() });
    assert!(
        mover.path.is_some(),
        "the advance route must survive firing"
    );
    assert!(state.unit(target).unwrap().hp < before_hp);
    assert!(
        report.events.iter().any(
            |event| matches!(event, Event::AttackHit { attacker, .. } if *attacker == mover.id)
        )
    );
}

#[test]
fn advance_chooses_equal_range_targets_by_id() {
    let mut state = open_arena(
        20,
        12,
        vec![
            unit(0, UnitKind::Sentinel, 4, 4),
            unit(1, UnitKind::Harvester, 6, 3),
            unit(1, UnitKind::Harvester, 6, 5),
        ],
    )
    .build()
    .unwrap();
    let (mover, lower, higher) = (
        state.units()[0].id,
        state.units()[1].id,
        state.units()[2].id,
    );
    face_target(&mut state, mover, Target::Unit(lower));
    let full = UnitKind::Harvester.stats().max_hp;

    state.tick(&[cmd(0, orders::advance([mover], TilePos::new(14, 4)))]);

    assert!(
        state.unit(lower).unwrap().hp < full,
        "the lower id wins an exact distance tie"
    );
    assert_eq!(
        state.unit(higher).unwrap().hp,
        full,
        "one ready primary weapon takes one deterministic shot"
    );
}

#[test]
fn advance_does_not_fire_a_secondary_weapon() {
    let mut state = open_arena(
        20,
        12,
        vec![
            unit(0, UnitKind::Sentinel, 4, 4),
            unit(1, UnitKind::Talon, 6, 4),
        ],
    )
    .build()
    .unwrap();
    let (mover, flyer) = (state.units()[0].id, state.units()[1].id);
    let before = state.unit(flyer).unwrap().hp;

    let report = state.tick(&[cmd(0, orders::advance([mover], TilePos::new(14, 4)))]);

    assert_eq!(
        state.unit(flyer).unwrap().hp,
        before,
        "Advance promises primary-weapon pot-shots, not sidearm fire"
    );
    assert!(
        !report
            .events
            .iter()
            .any(|event| matches!(event, Event::AttackHit { attacker, .. } if *attacker == mover)),
        "the Sentinel's anti-air secondary stays quiet"
    );
    assert!(matches!(
        state.unit(mover).unwrap().order,
        Order::Advance { .. }
    ));
}

#[test]
fn advance_respects_cover_without_diverting_around_it() {
    let mut state = open_arena_with(
        20,
        12,
        vec![
            unit(0, UnitKind::Sentinel, 4, 4),
            unit(1, UnitKind::Harvester, 6, 4),
        ],
        |rows| rows[4][5] = '#',
    )
    .build()
    .unwrap();
    let (mover, target) = (state.units()[0].id, state.units()[1].id);
    let before = state.unit(target).unwrap().hp;
    let goal = TilePos::new(4, 8);

    let report = state.tick(&[cmd(0, orders::advance([mover], goal))]);

    assert_eq!(
        state.unit(target).unwrap().hp,
        before,
        "direct primary fire cannot pass through rock"
    );
    assert!(
        !report
            .events
            .iter()
            .any(|event| matches!(event, Event::AttackHit { attacker, .. } if *attacker == mover))
    );
    assert_eq!(
        commanded(state.unit(mover).unwrap().order),
        Order::Advance { goal: goal.into() },
        "cover cannot turn the route into a chase"
    );
}

#[test]
fn advance_projectiles_launch_unguided_without_stopping() {
    let mut state = open_arena(
        24,
        14,
        vec![
            unit(0, UnitKind::Avalanche, 4, 5),
            unit(0, UnitKind::Sentinel, 9, 7),
            unit(1, UnitKind::Harvester, 11, 5),
        ],
    )
    .build()
    .unwrap();
    let (launcher, victim) = (state.units()[0].id, state.units()[2].id);
    face_target(&mut state, launcher, Target::Unit(victim));
    let before_pos = state.unit(launcher).unwrap().pos;
    let before_hp = state.unit(victim).unwrap().hp;
    assert!(
        state.can_see(
            aftermine_sim::PlayerId(0),
            state.unit(victim).unwrap().tile()
        ),
        "the allied spotter makes the launch legal"
    );

    let report = state.tick(&[cmd(0, orders::advance([launcher], TilePos::new(17, 5)))]);

    assert!(
        report.events.iter().any(|event| matches!(
            event,
            Event::ShellLaunched {
                shooter: Target::Unit(id),
                ..
            } if *id == launcher
        )),
        "the Avalanche primary uses the ordinary projectile pipeline"
    );
    assert_eq!(
        state.unit(victim).unwrap().hp,
        before_hp,
        "an unguided shell does not deal launch-tick damage"
    );
    assert_ne!(
        state.unit(launcher).unwrap().pos,
        before_pos,
        "launching does not stop the Advance"
    );
    assert!(matches!(
        state.unit(launcher).unwrap().order,
        Order::Advance { .. }
    ));
}

#[test]
fn advance_never_fires_into_fog() {
    let mut state = open_arena(
        26,
        14,
        vec![
            unit(0, UnitKind::Avalanche, 4, 5),
            unit(1, UnitKind::Harvester, 12, 5),
        ],
    )
    .build()
    .unwrap();
    let (bombard, unseen) = (state.units()[0].id, state.units()[1].id);
    assert!(
        !state.can_see(
            aftermine_sim::PlayerId(0),
            state.unit(unseen).unwrap().tile()
        ),
        "the victim starts inside weapon range but outside all allied sight"
    );
    let before_hp = state.unit(unseen).unwrap().hp;

    let report = state.tick(&[cmd(0, orders::advance([bombard], TilePos::new(18, 5)))]);

    assert_eq!(state.unit(unseen).unwrap().hp, before_hp);
    assert!(
        !report.events.iter().any(|event| matches!(
            event,
            Event::ShellLaunched {
                shooter: Target::Unit(id),
                ..
            } if *id == bombard
        )),
        "weapon range is not free vision"
    );
    assert!(matches!(
        state.unit(bombard).unwrap().order,
        Order::Advance { .. }
    ));
}

#[test]
fn advance_never_chases_an_out_of_range_bystander() {
    let mut state = open_arena(
        22,
        13,
        vec![
            unit(0, UnitKind::Sentinel, 3, 3),
            unit(1, UnitKind::Harvester, 8, 7),
        ],
    )
    .build()
    .unwrap();
    let (mover, bystander) = (state.units()[0].id, state.units()[1].id);
    let before_hp = state.unit(bystander).unwrap().hp;
    let goal = TilePos::new(17, 3);
    state.tick(&[cmd(0, orders::advance([mover], goal))]);

    run_until(&mut state, 400, |state, _| {
        let mover = state.unit(mover).unwrap();
        mover.tile() == goal && mover.order == Order::Idle
    });
    assert_eq!(state.unit(bystander).unwrap().hp, before_hp);
}

#[test]
fn advance_ignores_retaliation_and_pacifists_use_plain_move() {
    let mut state = open_arena(
        20,
        12,
        vec![
            unit(0, UnitKind::Sentinel, 4, 4),
            unit(0, UnitKind::Harvester, 4, 6),
            unit(1, UnitKind::Sentinel, 6, 4),
        ],
    )
    .build()
    .unwrap();
    let (guard, worker, attacker) = (
        state.units()[0].id,
        state.units()[1].id,
        state.units()[2].id,
    );
    let goal = TilePos::new(14, 4);
    state.tick(&[
        cmd(0, orders::advance([guard, worker], goal)),
        cmd(1, orders::attack([attacker], Target::Unit(guard))),
    ]);

    assert!(matches!(
        state.unit(guard).unwrap().order,
        Order::Advance { .. }
    ));
    assert!(matches!(
        state.unit(worker).unwrap().order,
        Order::Run { .. }
    ));
}

#[test]
fn rock_is_cover_until_the_attacker_repositions() {
    // Attacker and victim sit exactly 2 tiles apart — inside range 2.5 —
    // with a 1-thick rock wall between them. Without LOS the first shot
    // would land on the command tick from the starting tile; with it, the
    // attacker must first walk around either end of the wall.
    let scenario = Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "cover".into(),
        map: vec![
            "############".into(),
            "#1.........#".into(),
            "#....#.....#".into(),
            "#....#.....#".into(),
            "#....#.....#".into(),
            "#........2.#".into(),
            "#..........#".into(),
            "############".into(),
        ],
        players: arena(vec![]).players,
        units: vec![
            unit(0, UnitKind::Sentinel, 4, 3),
            unit(1, UnitKind::Harvester, 6, 3),
        ],
        buildings: Vec::new(),
        meta: None,
    };
    let mut state = scenario.build().unwrap();
    let (attacker, victim) = (state.units()[0].id, state.units()[1].id);
    let start_tile = state.unit(attacker).unwrap().tile();
    let mut first_hit_tile = None;
    let mut events = state
        .tick(&[cmd(0, orders::attack([attacker], Target::Unit(victim)))])
        .events;
    for _ in 0..600 {
        if first_hit_tile.is_none() && events.iter().any(|e| matches!(e, Event::AttackHit { .. })) {
            first_hit_tile = Some(state.unit(attacker).unwrap().tile());
        }
        if state.unit(victim).is_none() {
            break;
        }
        events = state.tick(&[]).events;
    }
    assert!(state.unit(victim).is_none(), "victim must eventually die");
    let hit_tile = first_hit_tile.expect("a hit must have been observed");
    assert_ne!(
        hit_tile, start_tile,
        "the first shot must come from a repositioned tile — firing through \
         the rock means LOS failed"
    );
}

#[test]
fn buildings_are_not_cover_only_terrain_is() {
    // The rock test's mirror image: same 2-tile spacing inside range 2.5,
    // but the wall is a building. Buildings block movement, never bullets,
    // so the first shot lands on the command tick from the starting tile.
    let scenario = Scenario {
        players: players(200),
        buildings: vec![BuildingSpec {
            player: 1,
            kind: BuildingKind::Array,
            x: 5,
            y: 3,
        }],
        ..open_arena(
            12,
            8,
            vec![
                unit(0, UnitKind::Sentinel, 4, 3),
                unit(1, UnitKind::Harvester, 6, 3),
            ],
        )
    };
    let mut state = scenario.build().unwrap();
    let (attacker, victim) = (state.units()[0].id, state.units()[1].id);
    face_target(&mut state, attacker, Target::Unit(victim));
    let start_tile = state.unit(attacker).unwrap().tile();
    let events = state
        .tick(&[cmd(0, orders::attack([attacker], Target::Unit(victim)))])
        .events;
    assert!(
        events.iter().any(|e| matches!(e, Event::AttackHit { .. })),
        "the shot must land on the command tick — a building on the line is \
         not cover"
    );
    assert_eq!(
        state.unit(attacker).unwrap().tile(),
        start_tile,
        "no repositioning: the attacker fires from where it stands"
    );
}

#[test]
fn a_turret_fires_past_the_building_flush_against_it() {
    // A 1x1 building flush against a Turret must not shadow its arc: the
    // turret has no repositioning fallback and would go quiet. Cover is
    // terrain-only, so the turret fires straight through its neighbor.
    let scenario = Scenario {
        players: players(200),
        buildings: vec![
            BuildingSpec {
                player: 0,
                kind: BuildingKind::Turret,
                x: 4,
                y: 3,
            },
            BuildingSpec {
                player: 0,
                kind: BuildingKind::Array,
                x: 5,
                y: 3,
            },
        ],
        ..open_arena(12, 8, vec![unit(1, UnitKind::Harvester, 6, 3)])
    };
    let mut state = scenario.build().unwrap();
    let victim = state.units()[0].id;
    // 60 hp / 12 damage every 25 ticks: dead within ~110 ticks.
    run_until(&mut state, 200, |s, _| s.unit(victim).is_none());
}

#[test]
fn an_unbuilt_site_is_no_sandbag() {
    // Construction claims ground the tick it is placed — but a foundation
    // is a slab, not a wall. Dropping a site on the fire line must not buy
    // instant hard cover.
    let scenario = Scenario {
        players: players(200),
        ..open_arena(
            12,
            8,
            vec![
                unit(0, UnitKind::Sentinel, 4, 3),
                unit(1, UnitKind::Harvester, 6, 3),
                unit(1, UnitKind::Harvester, 5, 5),
            ],
        )
    };
    let mut state = scenario.build().unwrap();
    let (attacker, victim, builder) = (
        state.units()[0].id,
        state.units()[1].id,
        state.units()[2].id,
    );
    face_target(&mut state, attacker, Target::Unit(victim));
    let start_tile = state.unit(attacker).unwrap().tile();
    // The site claims the line tile on the command tick.
    state.tick(&[cmd(
        1,
        orders::build([builder], BuildingKind::Array, TilePos::new(5, 3)),
    )]);
    let site = state
        .buildings()
        .iter()
        .find(|b| b.kind == BuildingKind::Array)
        .expect("the site must have been placed");
    assert!(!site.built(), "the blocker must be an unbuilt foundation");
    let events = state
        .tick(&[cmd(0, orders::attack([attacker], Target::Unit(victim)))])
        .events;
    assert!(
        events.iter().any(|e| matches!(e, Event::AttackHit { .. })),
        "the shot must land on the command tick — an unbuilt site is not cover"
    );
    assert_eq!(
        state.unit(attacker).unwrap().tile(),
        start_tile,
        "no repositioning: the attacker fires from where it stands"
    );
}

#[test]
fn idle_sentinel_auto_acquires_intruder() {
    let mut state = arena(vec![
        unit(0, UnitKind::Sentinel, 4, 6),
        unit(1, UnitKind::Harvester, 8, 6), // 4 tiles away, inside aggro 5
    ])
    .build()
    .unwrap();
    let victim = state.units()[1].id;
    // No command at all: the sentinel should pick the fight itself.
    run_until(&mut state, 300, |s, _| s.unit(victim).is_none());
}

#[test]
fn lancer_fires_from_beyond_bombard_sight_and_retaliation_answers() {
    // The lancer opens fire from 5.4 tiles — outside the bombard's own
    // sight (5), inside rail range (5.5). The bombard survives a rail hit
    // and can answer ground (the rail one-shots the 60-hp sentinel, so the
    // line unit cannot play this role).
    // The first hit turns the victim on its attacker; the rail wins the
    // duel it opened, but the answer — one arcing shell already in
    // flight — lands after its shooter is dead. Shells outlive shooters.
    let mut state = open_arena(
        16,
        9,
        vec![
            unit(0, UnitKind::Bombard, 3, 6),
            unit(1, UnitKind::Lancer, 8, 4),
        ],
    )
    .build()
    .unwrap();
    let (victim, lancer) = (state.units()[0].id, state.units()[1].id);
    face_target(&mut state, lancer, Target::Unit(victim));
    face_target(&mut state, victim, Target::Unit(lancer));
    let d2 = {
        let a = state.unit(victim).unwrap().pos;
        let b = state.unit(lancer).unwrap().pos;
        a.dist_sq(b)
    };
    let vision = chassis::fx::Fx::from_num(UnitKind::Bombard.stats().vision);
    assert!(d2 > vision * vision, "test premise: outside bombard sight");

    state.tick(&[cmd(1, orders::attack([lancer], Target::Unit(victim)))]);
    // The lancer needs no approach: the first hit lands within a tick or
    // two; retaliation adopts the shooter before the spades deploy.
    run_until(&mut state, 10, |s, _| {
        s.unit(victim).unwrap().hp < UnitKind::Bombard.stats().max_hp
    });
    assert!(
        matches!(
            state.unit(victim).unwrap().order,
            Order::Attack { target, .. } if state.attack_view(state.unit(victim).unwrap().player, target).and_then(|v| v.entity) == Some(Target::Unit(lancer))
        ),
        "the bombard should turn on its attacker"
    );
    // The rail's second shot kills the bombard...
    run_until(&mut state, 400, |s, _| s.unit(victim).is_none());
    // ...and the posthumous shell still lands: the answer connected.
    run_until(&mut state, 400, |s, _| {
        s.unit(lancer).unwrap().hp < UnitKind::Lancer.stats().max_hp
    });
    assert!(
        state.unit(lancer).is_some(),
        "one shell wounds the rail, it does not kill it"
    );
}

#[test]
fn a_flank_pick_is_lethal_and_the_march_still_arrives() {
    // An open lane: the lancer sits 5.4 tiles off the march route —
    // outside the marchers' aggro, inside its own range — and picks one
    // off as the column passes. The rail one-shots the 60-hp sentinel, so
    // no answer is possible from a corpse and the sniper walks away clean.
    // What the ambush must not do is stop the army: the rearguard still
    // arrives. (The retaliation contract itself is covered by the bombard
    // tests; fight-then-win-then-resume by
    // hunt_engages_on_the_way_then_resumes.)
    let scenario = Scenario {
        players: players(200),
        ..open_arena(
            20,
            12,
            vec![
                unit(0, UnitKind::Sentinel, 3, 2),
                unit(0, UnitKind::Sentinel, 4, 1),
                unit(1, UnitKind::Lancer, 9, 7),
            ],
        )
    };
    let mut state = scenario.build().unwrap();
    let (marcher, rearguard, lancer) = (
        state.units()[0].id,
        state.units()[1].id,
        state.units()[2].id,
    );
    let goal = TilePos::new(16, 2);
    // The rearguard marches the y=1 lane: its closest approach to the
    // lancer is 6.0 tiles — outside inclusive aggro (5) from both sides
    // and outside rail range (5.5), so its journey stays a control.
    // Single-unit orders so each keeps the exact goal (a group order
    // would fan out ring goals and blur the arrival assertion).
    let rear_goal = TilePos::new(16, 1);
    state.tick(&[
        cmd(0, orders::hunt([marcher], goal)),
        cmd(0, orders::hunt([rearguard], rear_goal)),
    ]);
    // Let the march reach the firing window (dist 5.39: in lancer range,
    // outside sentinel aggro), then order the shot.
    run_until(&mut state, 200, |s, _| {
        s.unit(marcher).unwrap().tile() == TilePos::new(7, 2)
    });
    state.tick(&[cmd(1, orders::attack([lancer], Target::Unit(marcher)))]);
    // One rail hit is the whole story for a 60-hp marcher.
    run_until(&mut state, 20, |s, _| s.unit(marcher).is_none());
    let sniper = state.unit(lancer).unwrap();
    assert_eq!(
        sniper.hp,
        UnitKind::Lancer.stats().max_hp,
        "a corpse answers nothing — the sniper walks away clean"
    );
    run_until(&mut state, 600, |s, _| {
        let u = s.unit(rearguard).unwrap();
        u.tile() == rear_goal && u.order == Order::Idle
    });
}

#[test]
fn scuttler_wins_the_matchups_it_should_and_loses_the_rest() {
    // Scuttler vs harvester: quick shredding. Sentinel vs scuttler: the
    // line unit holds. Both by explicit attack so positioning is fixed.
    let mut state = arena(vec![
        unit(0, UnitKind::Scuttler, 4, 6),
        unit(1, UnitKind::Harvester, 6, 6),
    ])
    .build()
    .unwrap();
    let (rat, prey) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[cmd(0, orders::attack([rat], Target::Unit(prey)))]);
    run_until(&mut state, 200, |s, _| s.unit(prey).is_none());
    assert!(state.unit(rat).is_some());

    let mut state = arena(vec![
        unit(0, UnitKind::Sentinel, 4, 6),
        unit(1, UnitKind::Scuttler, 6, 6),
    ])
    .build()
    .unwrap();
    let (line, rat) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[cmd(1, orders::attack([rat], Target::Unit(line)))]);
    run_until(&mut state, 400, |s, _| s.unit(rat).is_none());
    assert!(state.unit(line).is_some(), "the sentinel holds the line");
}

#[test]
fn turret_holds_ground_and_dies_to_lancer_siege() {
    use aftermine_sim::stats::BuildingKind;
    // A finished enemy turret vs a scuttler rush: the rush loses. Then a
    // lancer sieges from beyond turret range and wins untouched.
    let scenario = Scenario {
        players: players(200),
        ..open_arena(
            20,
            12,
            vec![
                unit(0, UnitKind::Harvester, 3, 2),
                unit(1, UnitKind::Scuttler, 16, 5),
            ],
        )
    };
    let mut state = scenario.build().unwrap();
    let (builder, rat) = (state.units()[0].id, state.units()[1].id);
    let anchor = TilePos::new(5, 5);
    state.tick(&[cmd(
        0,
        orders::build([builder], BuildingKind::Turret, anchor),
    )]);
    let turret = building_id(&state, |b| b.anchor == anchor);
    run_until(&mut state, 600, |s, _| {
        s.building(turret)
            .is_some_and(aftermine_sim::Building::built)
    });
    // Builder clears the field so the duel is clean.
    state.tick(&[cmd(0, orders::run([builder], TilePos::new(2, 1)))]);
    // Fog: the scuttler can't target what it hasn't seen, so hunt in and
    // let fire-at-will find the turret.
    state.tick(&[cmd(1, orders::hunt([rat], TilePos::new(6, 5)))]);
    let events = run_until(&mut state, 600, |s, _| s.unit(rat).is_none());
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::TurretFired { .. })),
        "the turret did the killing"
    );
    assert!(state.building(turret).is_some_and(|b| b.hp > 0));

    // Now the siege, in a fresh world: a lancer at range 5.5 > turret 5.0
    // grinds it down without ever taking return fire.
    let scenario = Scenario {
        players: players(200),
        ..open_arena(
            20,
            12,
            vec![
                unit(0, UnitKind::Harvester, 3, 2),
                unit(1, UnitKind::Lancer, 16, 5),
            ],
        )
    };
    let mut state = scenario.build().unwrap();
    let (builder, lancer) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[cmd(
        0,
        orders::build([builder], BuildingKind::Turret, anchor),
    )]);
    let turret = building_id(&state, |b| b.anchor == anchor);
    run_until(&mut state, 600, |s, _| {
        s.building(turret)
            .is_some_and(aftermine_sim::Building::built)
    });
    state.tick(&[
        cmd(0, orders::run([builder], TilePos::new(2, 1))),
        cmd(1, orders::hunt([lancer], TilePos::new(6, 5))),
    ]);
    run_until(&mut state, 2000, |s, _| s.building(turret).is_none());
    assert_eq!(
        state.unit(lancer).unwrap().hp,
        UnitKind::Lancer.stats().max_hp,
        "the siege takes no return fire"
    );
}

#[test]
fn turret_fires_at_its_stated_cadence() {
    use aftermine_sim::stats::BuildingKind;
    // Build in peace (the target waits far outside aggro), then walk the
    // target into range and measure the shot interval.
    let mut state = arena(vec![
        unit(0, UnitKind::Harvester, 4, 6),
        unit(1, UnitKind::Sentinel, 13, 1),
    ])
    .build()
    .unwrap();
    let (builder, target) = (state.units()[0].id, state.units()[1].id);
    let anchor = TilePos::new(5, 6);
    state.tick(&[cmd(
        0,
        orders::build([builder], BuildingKind::Turret, anchor),
    )]);
    run_until(&mut state, 700, |s, _| {
        s.buildings()
            .iter()
            .any(|b| b.anchor == anchor && b.built())
    });
    // Builder clears out; the sentinel wanders in obliviously.
    state.tick(&[
        cmd(0, orders::run([builder], TilePos::new(2, 2))),
        cmd(1, orders::run([target], TilePos::new(8, 6))),
    ]);
    let mut fire_ticks: Vec<u64> = Vec::new();
    for _ in 0..600u32 {
        let report = state.tick(&[]);
        if report
            .events
            .iter()
            .any(|e| matches!(e, Event::TurretFired { .. }))
        {
            fire_ticks.push(state.current_tick());
        }
        if fire_ticks.len() >= 3 {
            break;
        }
    }
    let cooldown = u64::from(BuildingKind::Turret.base_stats().weapons[0].cooldown_ticks);
    assert!(fire_ticks.len() >= 3, "not enough shots observed");
    assert_eq!(
        fire_ticks[1] - fire_ticks[0],
        cooldown,
        "interval must equal cooldown_ticks, not cooldown_ticks + 1"
    );
    assert_eq!(fire_ticks[2] - fire_ticks[1], cooldown);
}

#[test]
fn bastion_has_artillery_reach_and_a_real_close_pressure_dead_zone() {
    let bastion_weapon = BuildingKind::Bastion.base_stats().weapons[0];
    assert_eq!(
        bastion_weapon.range,
        UnitKind::Bombard.stats().weapons[0].range,
        "the emplacement threatens the same nominal envelope as mobile artillery"
    );
    assert!(
        bastion_weapon.minimum_range > chassis::fx::Fx::ZERO,
        "the long gun needs explicit close-pressure counterplay"
    );

    let scenario = Scenario {
        players: players(200),
        buildings: vec![BuildingSpec {
            player: 0,
            kind: BuildingKind::Bastion,
            x: 7,
            y: 5,
        }],
        ..open_arena(20, 12, vec![unit(1, UnitKind::Scuttler, 9, 6)])
    };
    let mut state = scenario.build().unwrap();
    let bastion = building_id(&state, |building| building.kind == BuildingKind::Bastion);
    let scuttler = state.units()[0].id;
    let scuttler_hp = state.unit(scuttler).unwrap().hp;
    state.tick(&[cmd(
        1,
        orders::attack([scuttler], Target::Building(bastion)),
    )]);
    let events = run_until(&mut state, 1_500, |s, _| s.building(bastion).is_none());
    assert!(
        state.building(bastion).is_none(),
        "an isolated Bastion must fall to pressure established inside its dead zone"
    );
    assert_eq!(
        state.unit(scuttler).unwrap().hp,
        scuttler_hp,
        "the Bastion must not acquire or fire on a target inside its dead zone"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::ShellLaunched {
                shooter: Target::Building(id),
                ..
            } if *id == bastion
        )),
        "minimum range must be enforced at fire time, not merely advertised in stats"
    );
}

#[test]
fn bastion_opens_fire_beyond_its_dead_zone() {
    let scenario = Scenario {
        players: players(200),
        buildings: vec![BuildingSpec {
            player: 0,
            kind: BuildingKind::Bastion,
            x: 7,
            y: 5,
        }],
        ..open_arena(20, 12, vec![unit(1, UnitKind::Harvester, 13, 6)])
    };
    let mut state = scenario.build().unwrap();
    let bastion = building_id(&state, |building| building.kind == BuildingKind::Bastion);
    let target = state.units()[0].id;
    let before = state.unit(target).unwrap().hp;
    let events = run_until(&mut state, 200, |s, _| {
        s.unit(target).is_none_or(|unit| unit.hp < before)
    });
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::ShellLaunched {
                shooter: Target::Building(id),
                ..
            } if *id == bastion
        )),
        "a target outside the dead zone must still be acquired immediately"
    );
    assert!(
        state.unit(target).is_none_or(|unit| unit.hp < before),
        "a stationary target outside the dead zone must take the shell"
    );
}

#[test]
fn mirrored_duels_end_in_mutual_annihilation() {
    // The observable core of simultaneous resolution: two identical
    // sentinels ordered at each other die on the same tick. Inline damage
    // would let the earlier decider win every mirror duel with hp to spare.
    let mut state = arena(vec![
        unit(0, UnitKind::Sentinel, 4, 6),
        unit(1, UnitKind::Sentinel, 11, 6),
    ])
    .build()
    .unwrap();
    let (a, b) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[
        cmd(0, orders::attack([a], Target::Unit(b))),
        cmd(1, orders::attack([b], Target::Unit(a))),
    ]);
    run_until(&mut state, 400, |s, _| {
        s.unit(a).is_none() || s.unit(b).is_none()
    });
    assert!(
        state.unit(a).is_none() && state.unit(b).is_none(),
        "identical opponents must fall together, not by id order"
    );
}

// The earliest-survivor property (a victim of several beyond-aggro
// attackers answers the earliest one that survives) is structural: the
// busy-guard makes the first processed answer stick. The corpse-skip and
// interrupt tests exercise it.

#[test]
fn retaliation_interrupts_an_attack_on_a_corpse() {
    // The victim auto-acquires the adjacent scuttler during its own brain
    // step; the scuttler dies in the same volley that an out-of-aggro
    // lancer lands on the victim. The victim's attack order points at a
    // corpse — it must interrupt and answer the survivor, not stand mute
    // through the lancer's next cooldown. The victim is a bombard, which
    // survives the rail hit and answers ground.
    let mut state = arena(vec![
        unit(1, UnitKind::Scuttler, 5, 6), // id 0: bait, dies this tick
        unit(1, UnitKind::Lancer, 9, 4),   // id 1: the real threat
        unit(0, UnitKind::Lancer, 9, 7),   // id 2: executioner
        unit(0, UnitKind::Lancer, 10, 6),  // id 3: executioner
        unit(0, UnitKind::Bombard, 4, 6),  // id 4: the victim
    ])
    .build()
    .unwrap();
    let ids: Vec<UnitId> = state.units().iter().map(|u| u.id).collect();
    let (bait, sniper, c1, c2, v) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
    for (shooter, target) in [(sniper, v), (c1, bait), (c2, bait)] {
        face_target(&mut state, shooter, Target::Unit(target));
    }
    state.tick(&[
        cmd(1, orders::attack([sniper], Target::Unit(v))),
        cmd(0, orders::attack([c1, c2], Target::Unit(bait))),
    ]);
    assert!(state.unit(bait).is_none(), "the bait died in the volley");
    assert!(
        matches!(
            state.unit(v).unwrap().order,
            Order::Attack { target, .. } if state.attack_view(state.unit(v).unwrap().player, target).and_then(|v| v.entity) == Some(Target::Unit(sniper))
        ),
        "the victim must abandon the corpse and answer the sniper, got {:?}",
        state.unit(v).unwrap().order
    );
}

/// A gun firing on the move takes the same victim on a half-turned field
/// when two stand at exactly its distance, whichever of them has the lower id.
#[test]
fn an_advancing_gun_breaks_a_distance_tie_by_bearing_not_id() {
    const WIDTH: i32 = 28;
    const HEIGHT: i32 = 18;
    let turned = |(x, y): (i32, i32)| (WIDTH - 1 - x, HEIGHT - 1 - y);
    let first_shot = |start: (i32, i32), goal: (i32, i32), victims: [(i32, i32); 2], kind| {
        let mut units = vec![unit(0, UnitKind::Sentinel, start.0, start.1)];
        let mut buildings = Vec::new();
        for (x, y) in victims {
            match kind {
                Some(kind) => buildings.push(common::building(1, kind, x, y)),
                None => units.push(unit(1, UnitKind::Harvester, x, y)),
            }
        }
        let mut scenario = open_arena(WIDTH as usize, HEIGHT as usize, units);
        scenario.buildings = buildings;
        let mut state = scenario.build().unwrap();
        let id = state.units()[0].id;
        let goal = TilePos::new(goal.0, goal.1);
        face_toward(&mut state, id, goal.center());
        let mut commands = vec![cmd(0, orders::advance([id], goal))];
        for _ in 0..40 {
            let report = state.tick(&commands);
            commands.clear();
            let aimed = report.events.iter().find_map(|event| match event {
                Event::AttackHit {
                    attacker,
                    target_pos,
                    ..
                } if *attacker == id => Some(*target_pos),
                _ => None,
            });
            if let Some(aimed) = aimed {
                return aimed;
            }
        }
        panic!("the Sentinel never fired on the move");
    };
    let (start, goal) = ((8, 8), (14, 8));
    let (south, north) = ((9, 10), (9, 6));
    for kind in [None, Some(BuildingKind::Reclaimer)] {
        let shot = first_shot(start, goal, [south, north], kind);
        let mirrored = first_shot(
            turned(start),
            turned(goal),
            [turned(north), turned(south)],
            kind,
        );
        assert_eq!(
            mirrored,
            chassis::fx::Vec2Fx::new(
                chassis::fx::Fx::from_num(WIDTH) - shot.x,
                chassis::fx::Fx::from_num(HEIGHT) - shot.y,
            ),
            "{kind:?}"
        );
    }
}

/// An open field where a hostile Harvester at (20, 6) stands inside a ring
/// of rock `ring` tiles out: nothing outside can reach it, and rock blocks
/// every ground shot.
fn sealed_victim(
    ring: i32,
    units: Vec<aftermine_sim::scenario::UnitSpec>,
) -> (aftermine_sim::State, UnitId) {
    let mut units = units;
    units.push(unit(1, UnitKind::Harvester, 20, 6));
    let mut state = open_arena_with(40, 20, units, |rows| {
        for y in 6 - ring..=6 + ring {
            for x in 20 - ring..=20 + ring {
                if (x - 20).abs() == ring || (y - 6).abs() == ring {
                    rows[usize::try_from(y).unwrap()][usize::try_from(x).unwrap()] = '#';
                }
            }
        }
    })
    .build()
    .unwrap();
    let sealed = state.units().last().unwrap().id;
    state.tick(&[]);
    (state, sealed)
}

#[test]
fn a_hunt_passes_over_a_victim_it_can_neither_shoot_nor_reach_and_keeps_its_program() {
    // At y = 10 the march passes out of reach; at y = 8 it passes 2 tiles
    // off, in reach but with rock across the line.
    for row in [10, 8] {
        let (mut state, sealed) = sealed_victim(1, vec![unit(0, UnitKind::Sentinel, 5, row)]);
        let hunter = state.units()[0].id;
        let full = state.unit(sealed).unwrap().hp;
        state.tick(&[
            cmd(0, orders::hunt([hunter], TilePos::new(34, row))),
            cmd(0, orders::run([hunter], TilePos::new(34, 15)).queued()),
        ]);
        let events = run_until(&mut state, 1200, |s, _| {
            s.unit(hunter).unwrap().tile() == TilePos::new(34, 15)
        });
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, Event::OrderStalled { unit, .. } if *unit == hunter)),
            "row {row}: the march and its queued Run carried on"
        );
        assert_eq!(state.unit(sealed).unwrap().hp, full);
    }
}

#[test]
fn an_ordered_attack_on_a_victim_no_route_reaches_still_refuses() {
    // Every stand within the Sentinel's reach lies inside the ring; the
    // Kestrel spots the victim so the order validates.
    let (mut state, sealed) = sealed_victim(
        4,
        vec![
            unit(0, UnitKind::Sentinel, 20, 13),
            unit(0, UnitKind::Kestrel, 20, 8),
        ],
    );
    let hunter = state.units()[0].id;
    // The refusal can come on the command's own tick.
    let mut events = state
        .tick(&[cmd(0, orders::attack([hunter], Target::Unit(sealed)))])
        .events;
    events.extend(run(&mut state, 100));
    assert!(
        events.iter().any(|e| {
            matches!(e, Event::OrderStalled { unit, reason: aftermine_sim::StallReason::NoRoute, .. }
                if *unit == hunter)
        }),
        "Can't reach that"
    );
}

#[test]
fn an_escort_beside_a_victim_behind_rock_keeps_its_slot() {
    let (mut state, _) = sealed_victim(
        1,
        vec![
            unit(0, UnitKind::Harvester, 20, 9),
            unit(0, UnitKind::Sentinel, 20, 8),
        ],
    );
    let (lead, guard) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[cmd(0, orders::accompany([guard], lead))]);
    run(&mut state, 30);
    for _ in 0..300 {
        state.tick(&[]);
        assert!(
            matches!(state.unit(guard).unwrap().order, Order::Accompany { unit, .. } if unit == lead),
            "the escort never takes up a fight it cannot have"
        );
    }
}

#[test]
fn a_gun_still_takes_on_a_structure_it_can_shell_from_across_a_pit() {
    // Pits stop feet, not fire: the Breaker walks to the rim and shells the
    // Fabricator on the far bank.
    let mut scenario = open_arena_with(40, 20, vec![unit(0, UnitKind::Breaker, 8, 6)], |rows| {
        for row in rows.iter_mut().take(19).skip(1) {
            row[12] = '~';
            row[13] = '~';
        }
    });
    scenario
        .buildings
        .push(common::building(1, BuildingKind::Fabricator, 14, 6));
    let mut state = scenario.build().unwrap();
    let fabricator = building_id(&state, |b| b.kind == BuildingKind::Fabricator);
    let full = state.building(fabricator).unwrap().hp;
    run_until(&mut state, 600, |s, _| {
        s.building(fabricator).is_none_or(|b| b.hp < full)
    });
}

/// Units firing side by side keep their full body spacing: packed the way a
/// work crew packs, each hull in a firing line draws over the next.
#[test]
fn a_firing_line_keeps_full_body_spacing() {
    let mut units = Vec::new();
    for i in 0..8 {
        units.push(unit(0, UnitKind::Sentinel, 25 + i % 4, 9 + i / 4 * 2));
    }
    for i in 0..6 {
        units.push(unit(0, UnitKind::Lancer, 25 + i % 3, 15 + i / 3 * 2));
    }
    let mut state = Scenario {
        levels: Vec::new(),
        name: "firing-line".into(),
        mode: ScenarioMode::Sandbox,
        map: vec![".".repeat(48); 28],
        players: players(0),
        units,
        buildings: vec![common::building(1, BuildingKind::Foundry, 32, 11)],
        meta: None,
    }
    .build()
    .unwrap();
    let attackers: Vec<UnitId> = state.units().iter().map(|u| u.id).collect();
    let foundry = Target::Building(state.buildings()[0].id);
    state.tick(&[cmd(0, orders::attack(attackers, foundry))]);
    for _ in 1..120 {
        state.tick(&[]);
    }
    let before: Vec<_> = state.units().iter().map(|u| u.pos).collect();
    let mut firing = BTreeSet::new();
    for _ in 0..40 {
        firing.extend(
            state
                .tick(&[])
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::AttackHit { attacker, .. } => Some(*attacker),
                    _ => None,
                }),
        );
    }
    assert!(
        state.buildings()[0].hp > 0,
        "the target fell before the line settled"
    );
    let settled: Vec<_> = state
        .units()
        .iter()
        .zip(before)
        .filter(|(u, before)| {
            firing.contains(&u.id)
                && u.path.is_none()
                && u.pos.dist_sq(*before) <= Fx::lit("0.0001")
        })
        .map(|(u, _)| u)
        .collect();
    let mut touching = 0;
    for (at, a) in settled.iter().enumerate() {
        for b in &settled[at + 1..] {
            let (full, apart) = (
                a.kind.stats().radius + b.kind.stats().radius,
                a.pos.dist(b.pos),
            );
            assert!(
                apart >= full - aftermine_sim::stats::RULES.collision_slop,
                "{:?} and {:?} fire {apart:?} apart",
                a.id,
                b.id
            );
            touching += usize::from(apart < full + Fx::lit("0.1"));
        }
    }
    assert!(
        touching >= 4,
        "the line never closed up: {touching} touching pairs"
    );
}

/// `chaser` ordered onto a slower `victim` running east down an open lane:
/// the chaser's stops while the victim runs, its least and greatest gap to
/// the victim after its first shot, and its shots.
fn chase(chaser: UnitKind, victim: UnitKind) -> (u32, Fx, Fx, usize) {
    let scenario = open_arena_with(
        44,
        14,
        vec![unit(0, chaser, 3, 6), unit(1, victim, 8, 6)],
        |_| {},
    );
    let mut state = scenario.build().unwrap();
    let (hunter, runner) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[
        cmd(1, orders::run([runner], TilePos::new(40, 6))),
        cmd(0, orders::attack([hunter], Target::Unit(runner))),
    ]);
    let (mut stops, mut shots) = (0, 0);
    let (mut least, mut most) = (Fx::MAX, Fx::ZERO);
    for _ in 0..1200 {
        let events = state.tick(&[]).events;
        shots += events
            .iter()
            .filter(|e| matches!(e, Event::AttackHit { attacker, .. } if *attacker == hunter))
            .count();
        let (Some(h), Some(r)) = (state.unit(hunter), state.unit(runner)) else {
            break;
        };
        if r.path.is_none() {
            break;
        }
        if shots > 0 {
            stops += u32::from(h.path.is_none());
            least = least.min(h.pos.dist(r.pos));
            most = most.max(h.pos.dist(r.pos));
        }
    }
    (stops, least, most, shots)
}

#[test]
fn an_attacker_follows_a_fleeing_machine_firing_on_the_move() {
    for (chaser, victim) in [
        (UnitKind::Buzzard, UnitKind::Bombard),
        (UnitKind::Sentinel, UnitKind::Breaker),
    ] {
        let (stops, least, most, shots) = chase(chaser, victim);
        let range = chaser.stats().weapons[0].range;
        assert!(shots >= 2, "{chaser:?} fired on the move: {shots}");
        assert_eq!(stops, 0, "{chaser:?} never stopped while {victim:?} ran");
        assert!(
            most <= range + Fx::ONE,
            "{chaser:?} stayed in reach: {most}"
        );
        assert!(
            least >= range - Fx::ONE,
            "{chaser:?} kept pace instead of running it down: {least}"
        );
    }
}

#[test]
fn an_attacker_stands_to_fire_on_a_machine_that_holds_still() {
    let scenario = open_arena_with(
        30,
        14,
        vec![
            unit(0, UnitKind::Sentinel, 3, 6),
            unit(1, UnitKind::Surveyor, 8, 6),
        ],
        |_| {},
    );
    let mut state = scenario.build().unwrap();
    let (hunter, still) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[cmd(0, orders::attack([hunter], Target::Unit(still)))]);
    let events = run_until(&mut state, 600, |_, events| {
        events
            .iter()
            .any(|e| matches!(e, Event::AttackHit { attacker, .. } if *attacker == hunter))
    });
    assert!(!events.is_empty());
    run(&mut state, 20);
    assert!(
        state.unit(hunter).unwrap().path.is_none(),
        "it stands to fire"
    );
}

#[test]
fn an_attacker_keeps_firing_across_a_pit_at_a_machine_running_away() {
    let scenario = open_arena_with(
        30,
        20,
        vec![
            unit(0, UnitKind::Lancer, 7, 4),
            unit(1, UnitKind::Breaker, 10, 4),
        ],
        |rows| {
            for row in rows.iter_mut() {
                row[8] = '~';
                row[9] = '~';
            }
        },
    );
    let mut state = scenario.build().unwrap();
    let (lancer, runner) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[
        cmd(1, orders::run([runner], TilePos::new(12, 19))),
        cmd(0, orders::attack([lancer], Target::Unit(runner))),
    ]);
    let range = UnitKind::Lancer.stats().weapons[0].range;
    let (mut shots, mut stalls) = (0, 0);
    while let (Some(l), Some(r)) = (state.unit(lancer), state.unit(runner)) {
        if l.pos.dist(r.pos) > range {
            break;
        }
        assert!(
            matches!(l.order, Order::Attack { .. }),
            "it keeps its order while the runner is in reach"
        );
        for event in state.tick(&[]).events {
            match event {
                Event::AttackHit { attacker, .. } if attacker == lancer => shots += 1,
                Event::OrderStalled { unit, .. } if unit == lancer => stalls += 1,
                _ => {}
            }
        }
    }
    assert!(shots >= 2, "it fired from where it stood: {shots}");
    assert_eq!(stalls, 0);
}

#[test]
fn a_gun_backing_out_of_its_dead_zone_backs_off_at_its_own_speed() {
    let scenario = open_arena_with(
        30,
        14,
        vec![
            unit(0, UnitKind::Avalanche, 12, 6),
            unit(1, UnitKind::Avalanche, 15, 6),
        ],
        |_| {},
    );
    let mut state = scenario.build().unwrap();
    let (a, b) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[
        cmd(0, orders::attack([a], Target::Unit(b))),
        cmd(1, orders::attack([b], Target::Unit(a))),
    ]);
    let dead_zone = UnitKind::Avalanche.stats().weapons[0].minimum_range;
    let mut fastest = Fx::ZERO;
    for _ in 0..120 {
        let gap = state.unit(a).unwrap().pos.dist(state.unit(b).unwrap().pos);
        if gap >= dead_zone {
            break;
        }
        state.tick(&[]);
        fastest = fastest.max(state.unit(a).unwrap().drive_speed());
    }
    assert_eq!(
        fastest,
        UnitKind::Avalanche.stats().speed,
        "a retreat is no chase: it backs off at full speed"
    );
}

#[test]
fn a_hull_aimed_gun_that_leads_its_shot_stands_to_fire_at_a_runner() {
    let scenario = open_arena_with(
        30,
        22,
        vec![
            unit(0, UnitKind::Avalanche, 4, 8),
            unit(1, UnitKind::Breaker, 10, 8),
            unit(0, UnitKind::Kestrel, 10, 12),
        ],
        |_| {},
    );
    let mut state = scenario.build().unwrap();
    let (gun, runner) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[
        cmd(1, orders::run([runner], TilePos::new(18, 20))),
        cmd(0, orders::attack([gun], Target::Unit(runner))),
    ]);
    let stand = state.unit(gun).unwrap().pos;
    let events = run(&mut state, 120);
    assert_eq!(state.unit(gun).unwrap().pos, stand, "it stood to aim");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ShellLaunched { .. })),
        "and fired"
    );
}
