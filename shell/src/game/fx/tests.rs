use super::*;
use crate::game::{AlertKind, Game};
use crate::tests::support::{issue_tick, own_building, sandbox};
use aftermine_sim::{BuildingId, BuildingKind, Target, UnitId, UnitKind};

fn defense_report(kind: BuildingKind) -> crate::look::DefenseReport {
    crate::look::defense(kind).unwrap().report.unwrap()
}

#[test]
fn lethal_scuttler_bite_retains_the_visible_unit_surface() {
    let scenario = sandbox(
        30,
        22,
        2,
        &[
            (0, UnitKind::Scuttler, 11, 7),
            (1, UnitKind::Harvester, 12, 7),
        ],
        &[],
    );
    let mut game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    wire["units"][1]["hp"] = serde_json::json!(1);
    game.state.0 = std::sync::Arc::new(serde_json::from_value(wire).unwrap());
    game.issue(aftermine_sim::Command::Attack {
        units: vec![UnitId(0)],
        target: Target::Unit(UnitId(1)).into(),
        queue: false,
    });
    for _ in 0..40 {
        game.do_tick();
        if game.state.unit(UnitId(1)).is_none() {
            break;
        }
    }
    assert!(game.state.unit(UnitId(1)).is_none());
    assert!(game.presentation.fx.iter().any(|effect| matches!(
        effect.kind,
        EffectKind::DirectShot {
            style: ShotStyle::Contact,
            surface: Some(HitSurface::Unit(UnitHit {
                body: UnitBody {
                    kind: UnitKind::Harvester,
                    ..
                },
                ..
            })),
            ..
        }
    )));
}

#[test]
fn building_reports_keep_surface_facts_through_the_lethal_tick() {
    for lethal in [false, true] {
        let scenario = sandbox(
            30,
            22,
            2,
            &[(0, UnitKind::Sentinel, 11, 7)],
            &[(1, BuildingKind::Fabricator, 13, 9)],
        );
        let mut game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
        if lethal {
            let mut wire = serde_json::to_value(&*game.state).unwrap();
            wire["buildings"][0]["hp"] = serde_json::json!(1);
            game.state.0 = std::sync::Arc::new(serde_json::from_value(wire).unwrap());
        }
        let mut reference = (*game.state).clone();
        let command = aftermine_sim::Command::Attack {
            units: vec![UnitId(0)],
            target: Target::Building(BuildingId(0)).into(),
            queue: false,
        };
        game.issue(command.clone());
        let expected = reference.tick(&[aftermine_sim::PlayerCommand {
            player: game.presentation.human,
            command,
        }]);
        let report = game.do_tick();
        assert_eq!(game.state.hash(), reference.hash());
        assert_eq!(report.events, expected.events);
        assert_eq!(game.state.building(BuildingId(0)).is_none(), lethal);
        let hit = game
            .presentation
            .fx
            .iter()
            .find_map(|effect| match effect.kind {
                EffectKind::DirectShot {
                    surface: Some(HitSurface::Building(hit)),
                    ..
                } => Some(hit),
                _ => None,
            })
            .expect("ordinary and lethal hits both retain the building outline");
        assert_eq!(hit.kind, BuildingKind::Fabricator);
        assert_eq!(hit.anchor, Vec2::new(13., 9.));
    }
}

#[test]
fn unseen_buildings_do_not_supply_surface_facts() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.units.clear();
    for player in &mut scenario.players {
        player.bot_config = None;
    }
    let game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
    let hidden = game
        .state
        .buildings()
        .iter()
        .find(|building| building.player != game.presentation.human)
        .unwrap();
    assert!(
        game.presentation
            .building_hit(&game.state, hidden.id)
            .is_none()
    );
    assert!(
        game.presentation
            .payload_surface(
                &game.state,
                None,
                game.presentation.human,
                world_vec(hidden.center()),
                aftermine_sim::stats::DomainMask::GROUND,
            )
            .is_none()
    );
}

/// Points the camera away from `at`, so an alert raised there sounds.
fn look_away(game: &mut Game, at: Vec2) {
    for corner in [Vec2::splat(1.0e4), Vec2::ZERO] {
        game.presentation.camera.show(corner, 96.0);
        if !game.presentation.camera.in_view(at, 0.0) {
            return;
        }
    }
    panic!("no framing leaves {at} off screen");
}

fn blind_bulwark_scene(victim: UnitKind) -> Game {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    let mut rows = vec![vec!['.'; 40]; 30];
    rows[27][1] = '1';
    rows[27][37] = '2';
    scenario.map = rows
        .into_iter()
        .map(|row| row.into_iter().collect())
        .collect();
    for player in &mut scenario.players {
        player.bot_config = None;
    }
    scenario.units = vec![aftermine_sim::scenario::UnitSpec {
        player: 0,
        kind: victim,
        x: 12,
        y: 8,
    }];
    scenario.buildings = vec![
        aftermine_sim::scenario::BuildingSpec {
            player: 1,
            kind: BuildingKind::Turret,
            x: 5,
            y: 6,
        },
        aftermine_sim::scenario::BuildingSpec {
            player: 1,
            kind: BuildingKind::Array,
            x: 5,
            y: 16,
        },
    ];
    let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
    // The gun already bears on the victim's tile, where radar places it.
    let gun_heading = {
        let turret = game
            .state
            .buildings()
            .iter()
            .find(|building| building.kind == BuildingKind::Turret)
            .unwrap();
        chassis::compass::heading_of(game.state.units()[0].tile().center() - turret.center())
    };
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    for building in wire["buildings"].as_array_mut().unwrap() {
        if building["kind"] == "turret" {
            building["tier"] = serde_json::json!(2);
            building["gun_heading"] = serde_json::json!(gun_heading);
        }
    }
    let state: aftermine_sim::State = serde_json::from_value(wire).unwrap();
    state.validate_invariants().unwrap();
    let turret = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::Turret)
        .unwrap();
    let range = turret.stats().weapons[0].range;
    assert!(
        state
            .buildings()
            .iter()
            .filter(|building| state.hostile(turret.player, building.player))
            .all(|building| {
                turret
                    .center()
                    .dist_sq(building.closest_point_to(turret.center()))
                    > range * range
            }),
        "visible buildings must not preempt the blind-fire fixture's radar target"
    );
    game.replace_state_after_jump(&state);
    assert!(
        state
            .vision(aftermine_sim::PlayerId(1))
            .tracks()
            .iter()
            .any(|track| track.visible_unit.is_none())
    );
    game
}

#[test]
fn blind_hitscan_damage_alerts_only_its_owner_in_live_and_playback() {
    let mut live = blind_bulwark_scene(UnitKind::Excavator);
    let victim = live.state.units()[0].id;
    let before = live.state.unit(victim).unwrap().hp;
    let at = world_vec(live.state.unit(victim).unwrap().pos);
    look_away(&mut live, at);
    let report = live.do_tick();
    assert_eq!(live.state.unit(victim).unwrap().hp, before - 60);
    assert!(
        report
            .events
            .iter()
            .any(|event| matches!(event, Event::TurretFired { target: None, .. }))
    );
    assert_eq!(live.presentation.alerts.len(), 1);
    assert_eq!(
        live.presentation
            .sounds_pending
            .iter()
            .filter(|(sound, _)| *sound == SoundKind::Alert)
            .count(),
        1
    );
    for human in [0, 1] {
        let mut playback = blind_bulwark_scene(UnitKind::Excavator);
        playback.presentation.human = aftermine_sim::PlayerId(human);
        playback
            .presentation
            .remember_previous_tick(&playback.state);
        playback
            .presentation
            .observe_tick(&live.state, &report.events, &report.movement);
        assert_eq!(playback.presentation.alerts.len(), usize::from(human == 0));
        assert_eq!(playback.presentation.last_alert.is_some(), human == 0);
        assert!(playback.presentation.aim_unit_targets.is_empty());
    }
}

#[test]
fn blind_hitscan_miss_does_not_raise_an_attack_alert() {
    // Radar names a contact's domain, so no gun fires on a blip it cannot
    // hit. A miss is replayed instead: a real blind shot observed without
    // any damage evidence.
    let mut live = blind_bulwark_scene(UnitKind::Excavator);
    let report = live.do_tick();
    assert!(
        report
            .events
            .iter()
            .any(|event| matches!(event, Event::TurretFired { target: None, .. }))
    );
    let missed: Vec<_> = report
        .events
        .iter()
        .filter(|event| !matches!(event, Event::DamageTaken { .. }))
        .cloned()
        .collect();
    let mut game = blind_bulwark_scene(UnitKind::Excavator);
    game.presentation.remember_previous_tick(&game.state);
    game.presentation
        .observe_tick(&game.state, &missed, &report.movement);
    assert!(game.presentation.alerts.is_empty());
    assert!(
        !game
            .presentation
            .sounds_pending
            .iter()
            .any(|(sound, _)| *sound == SoundKind::Alert)
    );
}

#[test]
fn anonymous_unit_hitscan_uses_owner_damage_evidence_for_alerts() {
    let mut source = blind_bulwark_scene(UnitKind::Excavator);
    let report = source.do_tick();
    let events: Vec<_> = report
        .events
        .iter()
        .map(|event| match event {
            Event::TurretFired {
                turret_pos,
                target_pos,
                ..
            } => Event::AttackHit {
                attacker: UnitId(99),
                attacker_kind: UnitKind::Lancer,
                weapon: 0,
                target: None,
                attacker_pos: *turret_pos,
                target_pos: *target_pos,
            },
            other => other.clone(),
        })
        .collect();
    for (human, hit) in [(0, true), (1, true), (0, false)] {
        let mut game = blind_bulwark_scene(UnitKind::Excavator);
        game.presentation.human = aftermine_sim::PlayerId(human);
        let events: Vec<_> = events
            .iter()
            .filter(|event| hit || !matches!(event, Event::DamageTaken { .. }))
            .cloned()
            .collect();
        game.presentation.remember_previous_tick(&game.state);
        game.presentation.observe_tick(&source.state, &events, &[]);
        assert_eq!(
            game.presentation.alerts.len(),
            usize::from(human == 0 && hit)
        );
        assert!(game.presentation.aim_unit_targets.is_empty());
    }
}

#[test]
fn casualty_art_survives_unit_removal_in_live_and_playback() {
    for (kind, attacker) in [
        (UnitKind::Sentinel, UnitKind::Scuttler),
        (UnitKind::Kestrel, UnitKind::Flakhound),
        (UnitKind::Condor, UnitKind::Flakhound),
    ] {
        let mut scenario = aftermine_sim::Scenario::skirmish();
        for player in &mut scenario.players {
            player.bot_config = None;
        }
        scenario.units = vec![
            aftermine_sim::scenario::UnitSpec {
                player: 0,
                kind,
                x: 10,
                y: 10,
            },
            aftermine_sim::scenario::UnitSpec {
                player: 1,
                kind: attacker,
                x: 11,
                y: 10,
            },
        ];
        let mut live = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
        let mut wire = serde_json::to_value(&*live.state).unwrap();
        wire["units"][0]["hp"] = serde_json::json!(1);
        live.state.0 = std::sync::Arc::new(serde_json::from_value(wire).unwrap());
        let mut playback = Presentation::new(
            &live.state,
            live.presentation.human,
            Vec2::new(1280.0, 800.0),
        );
        let mut reference = (*live.state).clone();
        let mut died = false;
        for _ in 0..80 {
            let expected_body = UnitBody::capture(
                &live.presentation,
                &live.state,
                live.state.unit(UnitId(0)).unwrap(),
                false,
            );
            playback.remember_previous_tick(&reference);
            let expected = reference.tick(&[]);
            let report = live.do_tick();
            playback.observe_tick(&reference, &expected.events, &expected.movement);
            assert_eq!(live.state.hash(), reference.hash());
            if report.events.iter().any(|event| {
                matches!(
                    event,
                    Event::UnitDied {
                        unit: UnitId(0),
                        ..
                    }
                )
            }) {
                for presentation in [&live.presentation, &playback] {
                    assert!(reference.unit(UnitId(0)).is_none());
                    let body = presentation
                        .fx
                        .iter()
                        .find_map(|effect| match effect.kind {
                            EffectKind::Falling { body, seed: 0, .. }
                            | EffectKind::Debris { body, seed: 0, .. } => Some(body),
                            _ => None,
                        })
                        .expect("removed casualty retains its presentation");
                    assert_eq!(body.kind, kind);
                    assert_eq!(body.player, expected_body.player);
                    assert_eq!(body.rotation, expected_body.rotation);
                    assert_eq!(body.velocity, expected_body.velocity);
                }
                died = true;
                break;
            }
        }
        assert!(died, "{kind:?} must die in the staged engagement");
    }
}

#[test]
fn ground_death_keeps_the_eased_origin_and_respects_reduced_motion_yaw() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.units = vec![aftermine_sim::scenario::UnitSpec {
        player: 0,
        kind: UnitKind::Harvester,
        x: 10,
        y: 10,
    }];
    let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
    let unit = game.state.units()[0].clone();
    let mut slide = crate::slide_motion::SlideMotion::new(0);
    for tick in 1..=10 {
        slide.observe(
            tick,
            0.0,
            Vec2::new(0.11, 0.0),
            Vec2::new(0.0, 0.11),
            0.11,
            true,
        );
    }
    game.presentation.slide_motion.insert(unit.id.0, slide);
    let drawn = game.presentation.draw_pos(unit.id, unit.pos, 1.0);
    assert!((drawn - world_vec(unit.pos)).length() > 0.14);
    let eased_body = UnitBody::capture(&game.presentation, &game.state, &unit, false);
    let reduced_body = UnitBody::capture(&game.presentation, &game.state, &unit, true);
    assert!(
        (eased_body.rotation - reduced_body.rotation - crate::slide_motion::MAX_YAW).abs() < 1e-6
    );
    assert_eq!(
        reduced_body.rotation,
        game.presentation
            .draw_heading(unit.id, unit.weapon_heading(), 1.0)
    );
    game.presentation.remember_previous_tick(&game.state);
    game.presentation.slide_motion.clear();
    game.presentation.spawn_fx(
        &game.state,
        &[Event::UnitDied {
            unit: unit.id,
            pos: unit.pos,
            player: unit.player,
            kind: unit.kind,
            grounded: true,
        }],
    );
    let origin = game
        .presentation
        .fx
        .iter()
        .find_map(|effect| match effect.kind {
            EffectKind::Debris { at, seed, .. } if seed == unit.id.0 => Some(at),
            _ => None,
        })
        .expect("ground casualty has debris");
    assert_eq!(origin, drawn);
}

#[test]
fn wreck_capture_keeps_the_hull_bearing_when_the_turret_aims_away() {
    for kind in [
        UnitKind::Sentinel,
        UnitKind::Warden,
        UnitKind::Lancer,
        UnitKind::Buzzard,
    ] {
        let mut scenario = aftermine_sim::Scenario::skirmish();
        scenario.units = vec![aftermine_sim::scenario::UnitSpec {
            player: 0,
            kind,
            x: 8,
            y: 8,
        }];
        let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
        game.presentation.hull_heading.insert(0, (0.4, 0.7));
        let unit = game.state.unit(UnitId(0)).unwrap();
        assert!(
            (game
                .presentation
                .draw_heading(unit.id, unit.weapon_heading(), 1.0)
                - 0.7)
                .abs()
                > 0.1
        );
        assert!(
            (UnitBody::capture(&game.presentation, &game.state, unit, false).rotation - 0.7).abs()
                < 1e-6,
            "{kind:?}"
        );
    }
}

#[test]
fn a_falling_roc_keeps_each_gun_at_its_last_drawn_bearing() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.units = vec![aftermine_sim::scenario::UnitSpec {
        player: 0,
        kind: UnitKind::Roc,
        x: 8,
        y: 8,
    }];
    let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    wire["units"][0]["mounts"]["bearings"][0] = serde_json::json!(224);
    game.state.0 = std::sync::Arc::new(serde_json::from_value(wire).unwrap());
    let unit = game.state.unit(UnitId(0)).unwrap();
    let body = UnitBody::capture(&game.presentation, &game.state, unit, false);
    let resting = UnitBody::resting(unit.kind, unit.player, body.rotation);
    for slot in 0..2 {
        assert_eq!(
            body.mounts[slot],
            game.presentation.draw_mount_heading(unit, slot, 1.0)
        );
    }
    assert!(
        (body.mounts[0].unwrap() - resting.mounts[0].unwrap()).abs() > 0.1,
        "the port gun was turned off its rest"
    );
    assert!((body.mounts[1].unwrap() - resting.mounts[1].unwrap()).abs() < 1e-5);
    assert!(
        UnitBody::resting(UnitKind::Talon, unit.player, 0.0)
            .mounts
            .iter()
            .all(Option::is_none)
    );
}

#[test]
fn hostile_crash_contact_retains_feedback_when_it_kills_the_only_observer() {
    for witnessed in [true, false] {
        let mut scenario = aftermine_sim::Scenario::skirmish();
        scenario.map = vec![".".repeat(48); 32];
        scenario.map[2].replace_range(2..3, "1");
        scenario.map[2].replace_range(42..43, "2");
        for player in &mut scenario.players {
            player.bot_config = None;
        }
        scenario.units = vec![
            aftermine_sim::scenario::UnitSpec {
                player: 1,
                kind: UnitKind::Condor,
                x: 20,
                y: 25,
            },
            aftermine_sim::scenario::UnitSpec {
                player: 0,
                kind: UnitKind::Harvester,
                x: if witnessed { 20 } else { 4 },
                y: 25,
            },
        ];
        let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
        let at = chassis::grid::TilePos::new(20, 25).center();
        let crash = aftermine_sim::state::AircraftCrash {
            unit: UnitId(0),
            player: aftermine_sim::PlayerId(1),
            kind: UnitKind::Condor,
            heading: 0,
            launch: at,
            impact: at,
            started: 0,
            arrival: 13,
        };
        let mut wire = serde_json::to_value(&*game.state).unwrap();
        wire["units"].as_array_mut().unwrap().remove(0);
        wire["units"][0]["hp"] = serde_json::json!(40);
        wire["tick"] = serde_json::json!(13);
        wire["aircraft_crashes"] = serde_json::json!([crash]);
        for view in wire["vision"].as_array_mut().unwrap() {
            let tracks = view["tracking"]["tracks"].as_array_mut().unwrap();
            tracks.retain(|track| track["visible_unit"].as_u64() != Some(0));
            for track in tracks {
                for sample in track["history"].as_array_mut().unwrap() {
                    sample["tick"] = serde_json::json!(13);
                }
            }
        }
        game.replace_state_after_jump(&serde_json::from_value(wire).unwrap());
        let tile = chassis::grid::TilePos::containing(at);
        assert_eq!(game.my_vision().visible(tile), witnessed);
        game.present_ticks(1);
        assert!(!game.my_vision().visible(tile));
        assert_eq!(game.state.unit(UnitId(1)).is_none(), witnessed);
        assert_eq!(
            game.presentation
                .sounds_pending
                .contains(&(SoundKind::BuildingBoom, Some(world_vec(at)))),
            witnessed
        );
        assert_eq!(
            game.presentation
                .fogged_blasts
                .contains(&(SoundKind::BuildingBoom, world_vec(at))),
            !witnessed
        );
        assert_eq!(game.presentation.fx.iter().any(|effect| matches!(effect.kind,
            EffectKind::Falling { crash: Some(saved), impact_witnessed: true, .. } if saved.unit == crash.unit
        )), witnessed);
    }
}

#[test]
fn scheduled_crash_uses_sim_time_and_restores_after_a_seek() {
    let mut game = Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        Vec2::new(1280.0, 800.0),
    )
    .unwrap();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    let unit = wire["units"].as_array_mut().unwrap().remove(0);
    let crash = aftermine_sim::state::AircraftCrash {
        unit: serde_json::from_value(unit["id"].clone()).unwrap(),
        player: game.presentation.human,
        kind: UnitKind::Condor,
        heading: 32,
        launch: chassis::grid::TilePos::new(8, 8).center(),
        impact: chassis::grid::TilePos::new(9, 8).center(),
        started: 0,
        arrival: 13,
    };
    wire["tick"] = serde_json::json!(5);
    wire["aircraft_crashes"] = serde_json::json!([crash]);
    let state = serde_json::from_value(wire).unwrap();
    game.replace_state_after_jump(&state);
    game.clock.paused = true;
    let age = game.presentation.fx[0].age_at(game.state.current_tick(), 0.0);
    assert!((age - 4.0 * crate::game::TICK_DT).abs() < 1.0e-6);
    game.update_fx(30.0);
    assert_eq!(
        game.presentation.fx.len(),
        1,
        "a paused fall cannot expire on wall time"
    );
    assert_eq!(
        game.presentation.fx[0].age_at(game.state.current_tick(), 0.0),
        age
    );
    game.advance_ticks(4);
    assert_eq!(
        game.presentation.fx.len(),
        1,
        "a bulk seek restores a pending fall"
    );
    let fx = &game.presentation.fx[0];
    assert!(
        matches!(fx.kind, EffectKind::Falling { crash: Some(restored), .. } if restored == crash)
    );
    assert!(
        (fx.age_at(game.state.current_tick(), 0.5) - 8.5 * crate::game::TICK_DT).abs() < 1.0e-6
    );
    game.present_ticks(5);
    assert_eq!(game.state.current_tick(), 14);
    assert!(game.state.aircraft_crashes().is_empty());
    assert_eq!(
        game.presentation
            .fx
            .iter()
            .filter(|fx| matches!(fx.kind, EffectKind::Falling { crash: Some(_), .. }))
            .count(),
        1,
        "impact continues the same casualty effect without a duplicate explosion"
    );
}

#[test]
fn a_roc_s_bay_sounds_only_where_its_host_is_seen() {
    let roc = |player, x, y| aftermine_sim::scenario::UnitSpec {
        player,
        kind: UnitKind::Roc,
        x,
        y,
    };
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.units = vec![roc(0, 4, 4), roc(1, 6, 4), roc(1, 30, 18)];
    let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
    let [own, seen, hidden] = [0, 1, 2].map(|index| game.state.units()[index].clone());
    let vision = game.state.vision(aftermine_sim::PlayerId(0));
    assert!(
        vision.sees_unit(&seen),
        "premise: the near rival is in sight"
    );
    assert!(!vision.sees_unit(&hidden), "premise: the far rival is not");
    for (host, heard) in [(&own, true), (&seen, true), (&hidden, false)] {
        game.presentation.sounds_pending.clear();
        game.presentation.spawn_fx(
            &game.state,
            &[
                Event::DroneLaunched {
                    host: host.id,
                    drone: UnitId(98),
                    player: host.player,
                },
                Event::DroneDocked {
                    host: host.id,
                    drone: UnitId(99),
                    player: host.player,
                },
            ],
        );
        let expected = if heard {
            vec![
                (SoundKind::DroneLaunch, Some(world_vec(host.pos))),
                (SoundKind::DroneDock, Some(world_vec(host.pos))),
            ]
        } else {
            Vec::new()
        };
        assert_eq!(game.presentation.sounds_pending, expected, "{:?}", host.id);
    }
}

#[test]
fn hidden_casualty_does_not_reveal_art_or_audio() {
    let mut game = Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        Vec2::new(1280.0, 800.0),
    )
    .unwrap();
    let at = chassis::grid::TilePos::new(30, 20).center();
    assert!(
        !game
            .my_vision()
            .visible(chassis::grid::TilePos::containing(at))
    );
    game.presentation.fx_previous = PreviousEffects::capture(&game.presentation, &game.state);
    game.presentation.spawn_fx(
        &game.state,
        &[Event::UnitDied {
            unit: UnitId(999),
            kind: UnitKind::Condor,
            player: aftermine_sim::PlayerId(1),
            pos: at,
            grounded: false,
        }],
    );
    assert!(game.presentation.fx.is_empty());
    assert!(game.presentation.sounds_pending.is_empty());
}

#[test]
fn collapse_preserves_the_casualty_and_live_playback_state_parity() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    for player in &mut scenario.players {
        player.bot_config = None;
    }
    scenario.units = vec![aftermine_sim::scenario::UnitSpec {
        player: 1,
        kind: UnitKind::Scuttler,
        x: 10,
        y: 10,
    }];
    scenario.buildings = vec![aftermine_sim::scenario::BuildingSpec {
        player: 0,
        kind: BuildingKind::Bastion,
        x: 11,
        y: 10,
    }];
    let mut live =
        crate::game::Game::with_viewport(scenario, macroquad::prelude::vec2(1280.0, 800.0))
            .unwrap();
    let mut wire = serde_json::to_value(&*live.state).unwrap();
    let casualty = wire["buildings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|b| b["kind"] == "bastion")
        .unwrap();
    casualty["hp"] = serde_json::json!(1);
    live.state.0 = std::sync::Arc::new(serde_json::from_value(wire).unwrap());
    let mut playback = Presentation::new(
        &live.state,
        live.presentation.human,
        Vec2::new(1280.0, 800.0),
    );
    let mut reference = (*live.state).clone();
    let id = own_building(&live, BuildingKind::Bastion);
    for _ in 0..40 {
        playback.remember_previous_tick(&reference);
        let expected = reference.tick(&[]);
        let report = live.do_tick();
        playback.observe_tick(&reference, &expected.events, &expected.movement);
        assert_eq!(live.state.hash(), reference.hash());
        if report.events.iter().any(|event| matches!(event, aftermine_sim::Event::BuildingDestroyed { building, .. } if *building == id)) {
            assert!(live.state.building(id).is_none());
            for presentation in [&live.presentation, &playback] {
                assert!(presentation.fx.iter().any(|fx| matches!(fx.kind, EffectKind::Collapse { body, seed, .. } if body.kind == BuildingKind::Bastion && seed == id.0)));
                assert!(!presentation.fx.iter().any(|fx| matches!(fx.kind, EffectKind::Puff { .. })));
            }
            live.update_fx(4.6);
            assert!(!live.presentation.fx.iter().any(|fx| matches!(fx.kind, EffectKind::Collapse { .. })));
            return;
        }
    }
    panic!("the adjacent Scuttler must destroy the damaged Bastion");
}

#[test]
fn projectile_impacts_sound_on_visible_and_hidden_ground_for_either_owner() {
    use aftermine_sim::{PlayerId, ProjectileKind};
    for kind in [
        ProjectileKind::Shell,
        ProjectileKind::Missile,
        ProjectileKind::Bomb,
    ] {
        for player in [PlayerId(0), PlayerId(1)] {
            for visible in [true, false] {
                let mut scenario = aftermine_sim::Scenario::skirmish();
                for seat in &mut scenario.players {
                    seat.bot_config = None;
                }
                scenario.units.push(aftermine_sim::scenario::UnitSpec {
                    player: player.0,
                    kind: match kind {
                        ProjectileKind::Shell => UnitKind::Bombard,
                        ProjectileKind::Missile => UnitKind::Avalanche,
                        ProjectileKind::Bomb => UnitKind::Condor,
                    },
                    x: if player.0 == 0 { 8 } else { 28 },
                    y: 16,
                });
                let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
                let tile = if visible {
                    chassis::grid::TilePos::new(5, 5)
                } else {
                    chassis::grid::TilePos::new(30, 20)
                };
                assert_eq!(game.my_vision().visible(tile), visible);
                let at = tile.center();
                let shooter = game
                    .state
                    .units()
                    .iter()
                    .rev()
                    .find(|unit| unit.player == player)
                    .unwrap();
                let shell = aftermine_sim::state::Shell {
                    kind,
                    player,
                    shooter: Target::Unit(shooter.id),
                    launch: shooter.pos,
                    impact: at,
                    launched_at: 0,
                    arrival: 0,
                    damage: 1,
                    targets: aftermine_sim::stats::DomainMask::GROUND,
                    splash: None,
                };
                let mut wire = serde_json::to_value(&*game.state).unwrap();
                wire["shells"] = serde_json::json!([shell]);
                game.replace_state_after_jump(&serde_json::from_value(wire).unwrap());
                let mut reference = (*game.state).clone();
                let report = reference.tick(&[]);
                assert!(report.events.iter().any(
                    |event| matches!(event, Event::ShellLanded { at: impact, .. } if *impact == at)
                ));
                game.present_ticks(1);
                let sound = if kind == ProjectileKind::Missile {
                    SoundKind::RocketImpact
                } else {
                    SoundKind::Artillery
                };
                let witnessed = visible || player == game.presentation.human;
                assert_eq!(
                    game.presentation
                        .sounds_pending
                        .contains(&(sound, Some(world_vec(at)))),
                    witnessed,
                    "{kind:?}, {player:?}, visible={visible}"
                );
                assert_eq!(
                    game.presentation
                        .fogged_blasts
                        .contains(&(sound, world_vec(at))),
                    !witnessed,
                    "{kind:?}, {player:?}, visible={visible}"
                );
                assert_eq!(game.state.hash(), reference.hash());
                assert_eq!(game.my_vision().visible(tile), visible);
            }
        }
    }
}

#[test]
fn charge_detonation_plays_one_blast_and_preserves_other_building_losses() {
    for viewer in [0, 1, 2] {
        for collateral_charge in [false, true] {
            let mut map = vec![".".repeat(80); 40];
            for (x, y, mark) in [(3, 3, "1"), (60, 3, "2"), (65, 30, "3")] {
                map[y].replace_range(x..=x, mark);
            }
            let mut buildings = vec![serde_json::json!({
                "player": 1, "kind": "scuttle_charge", "x": 30, "y": 20
            })];
            if collateral_charge {
                buildings.push(serde_json::json!({
                    "player": 2, "kind": "scuttle_charge", "x": 31, "y": 20
                }));
            }
            let scenario = serde_json::from_value(serde_json::json!({
                "name": "Charge explosion audio", "map": map,
                "players": [
                    {"name": "Observer", "bot": false},
                    {"name": "Mine", "bot": true},
                    {"name": "Trigger", "bot": true}
                ],
                "units": [{"player": 2, "kind": "warden", "x": 30, "y": 20}],
                "buildings": buildings
            }))
            .unwrap();
            let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
            game.presentation.human = aftermine_sim::PlayerId(viewer);
            let tile = chassis::grid::TilePos::new(30, 20);
            if viewer == 0 {
                assert!(!game.my_vision().visible(tile));
            }
            look_away(&mut game, world_vec(tile.center()));
            let report = game.do_tick();
            if viewer == 0 {
                assert!(game.presentation.alerts.is_empty());
            } else if viewer == 2 && !collateral_charge {
                assert_eq!(
                    game.presentation.alerts,
                    vec![(
                        world_vec(tile.center()),
                        0.0,
                        crate::game::AlertKind::Attack
                    )]
                );
                assert!(
                    game.presentation
                        .sounds_pending
                        .iter()
                        .any(|(kind, _)| *kind == SoundKind::Alert)
                );
                let mut playback =
                    Game::with_viewport(game.scenario.clone(), Vec2::new(1280.0, 800.0)).unwrap();
                playback.presentation.human = game.presentation.human;
                playback
                    .presentation
                    .remember_previous_tick(&playback.state);
                playback
                    .presentation
                    .observe_tick(&game.state, &report.events, &report.movement);
                assert_eq!(playback.presentation.alerts, game.presentation.alerts);
            }
            let detonated: Vec<_> = report
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::ChargeDetonated { building, .. } => Some(*building),
                    _ => None,
                })
                .collect();
            assert_eq!(detonated.len(), 1);
            assert!(report.events.iter().any(|event| matches!(
                event, Event::BuildingDestroyed { building, .. } if *building == detonated[0]
            )));
            let other_losses = report.events.iter().filter(|event| matches!(
                event, Event::BuildingDestroyed { building, .. } if *building != detonated[0]
            )).count();
            assert_eq!(other_losses, usize::from(collateral_charge));
            let explosion_cues: Vec<_> = game
                .presentation
                .sounds_pending
                .iter()
                .copied()
                .filter(|(kind, _)| crate::mixer::spec(*kind).explosion)
                .chain(
                    game.presentation
                        .fogged_blasts
                        .iter()
                        .map(|(kind, at)| (*kind, Some(*at))),
                )
                .collect();
            if viewer == 0 {
                assert!(
                    !game
                        .presentation
                        .sounds_pending
                        .iter()
                        .any(|(kind, _)| crate::mixer::spec(*kind).explosion),
                    "a seat that sees none of it hears every blast set back"
                );
            }
            let mut expected = vec![(SoundKind::DemolitionBoom, Some(world_vec(tile.center())))];
            if collateral_charge {
                expected.push((
                    SoundKind::BuildingBoom,
                    Some(world_vec(tile.offset(1, 0).center())),
                ));
            }
            assert_eq!(
                explosion_cues.len(),
                expected.len(),
                "viewer={viewer}, collateral={collateral_charge}"
            );
            assert!(
                expected.iter().all(|cue| explosion_cues.contains(cue)),
                "viewer={viewer}, collateral={collateral_charge}"
            );
            let mixed = crate::audio_mix::frame_mix(
                explosion_cues,
                [],
                world_vec(tile.center()),
                Vec2::new(20.0, 12.5),
                32.0,
            );
            assert_eq!(mixed.len(), expected.len());
            assert!(
                mixed.iter().all(|sound| sound.gain > 0.99),
                "blasts beside the camera's center play at full level"
            );
        }
    }
}

#[test]
fn a_structure_loss_scorches_only_ground_its_watcher_saw_fall() {
    let mut game = Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        Vec2::new(1280.0, 800.0),
    )
    .unwrap();
    let human = game.presentation.human;
    let enemy = aftermine_sim::PlayerId(1);
    let hidden = chassis::grid::TilePos::new(30, 20).center();
    let seen = game
        .state
        .buildings()
        .iter()
        .find(|b| b.player == human)
        .expect("an own Foundry")
        .center();
    assert!(
        !game
            .my_vision()
            .visible(chassis::grid::TilePos::containing(hidden))
    );
    assert!(
        game.my_vision()
            .visible(chassis::grid::TilePos::containing(seen))
    );
    let lost = |building: u32, kind, player, pos| Event::BuildingDestroyed {
        building: BuildingId(building),
        kind,
        player,
        tier: 0,
        pos,
    };
    let turret = aftermine_sim::BuildingKind::Turret;
    game.presentation
        .spawn_fx(&game.state, &[lost(999, turret, enemy, hidden)]);
    assert!(
        game.presentation.scorches.is_empty(),
        "an unseen hostile loss leaves no mark"
    );
    game.presentation.spawn_fx(
        &game.state,
        &[
            Event::ChargeDetonated {
                building: BuildingId(998),
                player: enemy,
                at: hidden,
            },
            lost(
                998,
                aftermine_sim::BuildingKind::ScuttleCharge,
                enemy,
                hidden,
            ),
        ],
    );
    assert!(
        game.presentation.scorches.is_empty(),
        "nor does an unseen charge"
    );
    game.presentation
        .spawn_fx(&game.state, &[lost(997, turret, enemy, seen)]);
    assert_eq!(game.presentation.scorches.len(), 1, "a seen loss marks");
    game.presentation
        .spawn_fx(&game.state, &[lost(996, turret, human, hidden)]);
    assert_eq!(
        game.presentation.scorches.len(),
        2,
        "a player's own loss marks wherever it stood"
    );

    // A wide structure seen through one corner, its centre tile fogged.
    let wide = aftermine_sim::BuildingKind::ALL
        .into_iter()
        .find(|kind| kind.size() == (2, 2))
        .expect("a 2x2 structure");
    let vision = game.my_vision();
    let corner = (0..game.state.map().height())
        .flat_map(|y| (0..game.state.map().width()).map(move |x| chassis::grid::TilePos::new(x, y)))
        .find(|tile| vision.visible(*tile) && !vision.visible(tile.offset(1, 1)))
        .expect("an edge of sight");
    let centre = aftermine_sim::geometry::footprint_center(corner, (2, 2));
    assert!(
        !vision.visible(chassis::grid::TilePos::containing(centre)),
        "premise: its centre tile is fogged"
    );
    game.presentation
        .spawn_fx(&game.state, &[lost(995, wide, enemy, centre)]);
    assert_eq!(
        game.presentation.scorches.len(),
        3,
        "a loss seen through any of its tiles marks"
    );
}

#[test]
fn hidden_demolition_and_building_loss_sound_without_revealing_identity() {
    let mut game = Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        Vec2::new(1280.0, 800.0),
    )
    .unwrap();
    let at = chassis::grid::TilePos::new(30, 20).center();
    let player = aftermine_sim::PlayerId(1);
    assert!(
        !game
            .my_vision()
            .visible(chassis::grid::TilePos::containing(at))
    );
    let hash = game.state.hash();
    for event in [
        Event::ChargeDetonated {
            building: BuildingId(999),
            player,
            at,
        },
        Event::AttackHit {
            attacker: UnitId(999),
            attacker_kind: UnitKind::Sapper,
            weapon: 0,
            target: None,
            attacker_pos: at,
            target_pos: at,
        },
        Event::BuildingDestroyed {
            building: BuildingId(999),
            kind: aftermine_sim::BuildingKind::Turret,
            player,
            tier: 0,
            pos: at,
        },
    ] {
        game.presentation.fogged_blasts.clear();
        game.presentation.spawn_fx(&game.state, &[event]);
        assert!(game.presentation.sounds_pending.is_empty());
        assert_eq!(game.presentation.fogged_blasts.len(), 1);
        assert!(crate::mixer::spec(game.presentation.fogged_blasts[0].0).explosion);
        assert_eq!(game.presentation.fogged_blasts[0].1, world_vec(at));
        assert_eq!(game.state.hash(), hash);
        assert!(game.presentation.toasts.is_empty());
        assert!(
            !game
                .presentation
                .fx
                .iter()
                .any(|effect| matches!(effect.kind, EffectKind::Collapse { .. }))
        );
    }
    game.presentation.fogged_blasts.clear();
    let sentinel_fire = Event::AttackHit {
        attacker: UnitId(999),
        attacker_kind: UnitKind::Sentinel,
        weapon: 0,
        target: None,
        attacker_pos: at,
        target_pos: at,
    };
    game.presentation
        .spawn_fx(&game.state, std::slice::from_ref(&sentinel_fire));
    assert!(
        game.presentation.sounds_pending.is_empty() && game.presentation.fogged_blasts.is_empty(),
        "ordinary hidden firing remains silent"
    );

    game.presentation.stance = crate::game::Stance::Out;
    game.presentation.spawn_fx(
        &game.state,
        &[
            sentinel_fire,
            Event::BuildingDestroyed {
                building: BuildingId(999),
                kind: aftermine_sim::BuildingKind::Turret,
                player,
                tier: 0,
                pos: at,
            },
        ],
    );
    let heard: Vec<_> = game
        .presentation
        .sounds_pending
        .iter()
        .map(|(kind, _)| *kind)
        .collect();
    assert_eq!(
        heard,
        [SoundKind::SentinelFire, SoundKind::BuildingBoom],
        "lifted fog hears gunfire and blasts in the open"
    );
    assert!(game.presentation.fogged_blasts.is_empty());
}

#[test]
fn a_sapper_blast_is_witnessed_when_its_view_dies_with_an_ally_but_not_an_enemy() {
    let mut scenario = sandbox(60, 30, 3, &[(0, UnitKind::Harvester, 2, 2)], &[]);
    for (player, team) in scenario.players.iter_mut().zip([0, 0, 1]) {
        player.team = Some(team);
    }
    let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
    let at = chassis::grid::TilePos::new(50, 25).center();
    assert!(
        !game
            .my_vision()
            .visible(chassis::grid::TilePos::containing(at))
    );
    for (owner, witnessed) in [(1, true), (2, false)] {
        game.presentation.sounds_pending.clear();
        game.presentation.fogged_blasts.clear();
        game.presentation.spawn_fx(
            &game.state,
            &[
                Event::AttackHit {
                    attacker: UnitId(999),
                    attacker_kind: UnitKind::Sapper,
                    weapon: 0,
                    target: None,
                    attacker_pos: at,
                    target_pos: at,
                },
                Event::UnitDied {
                    unit: UnitId(999),
                    pos: at,
                    player: aftermine_sim::PlayerId(owner),
                    kind: UnitKind::Sapper,
                    grounded: true,
                },
            ],
        );
        assert_eq!(
            game.presentation
                .sounds_pending
                .contains(&(SoundKind::DemolitionBoom, Some(world_vec(at)))),
            witnessed,
            "owner={owner}"
        );
        assert_eq!(
            game.presentation
                .fogged_blasts
                .contains(&(SoundKind::DemolitionBoom, world_vec(at))),
            !witnessed,
            "owner={owner}"
        );
    }
}

#[test]
fn a_hostile_shell_raises_the_alarm_only_for_the_harm_it_does() {
    let mut game = crate::game::Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        macroquad::prelude::vec2(1280.0, 800.0),
    )
    .unwrap();
    let human = game.presentation.human;
    let pos = game
        .state
        .units()
        .iter()
        .find(|unit| unit.player == human)
        .expect("an own unit")
        .pos;
    let enemy = aftermine_sim::PlayerId::from_index(1);
    assert!(game.state.hostile(human, enemy), "premise");
    let landed = aftermine_sim::Event::ShellLanded {
        player: enemy,
        at: pos,
        targets: aftermine_sim::stats::DomainMask::GROUND,
        splash: Some(chassis::fx::Fx::from_num(2)),
    };
    game.presentation
        .spawn_fx(&game.state, std::slice::from_ref(&landed));
    assert!(
        game.presentation.alerts.is_empty(),
        "a shell that hurts nothing is no attack"
    );
    game.presentation.spawn_fx(
        &game.state,
        &[
            landed,
            aftermine_sim::Event::DamageTaken { player: human, pos },
        ],
    );
    assert_eq!(game.presentation.alerts.len(), 1, "its harm alerts");
}

#[test]
fn impact_metadata_is_consumed_in_landing_order() {
    let mut game = crate::game::Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        macroquad::prelude::vec2(1280.0, 800.0),
    )
    .unwrap();
    game.state.tick(&[]);
    let at = game.state.units()[0].pos;
    for kind in [
        aftermine_sim::ProjectileKind::Missile,
        aftermine_sim::ProjectileKind::Shell,
    ] {
        game.presentation
            .fx_previous
            .shells
            .push(aftermine_sim::state::Shell {
                kind,
                shooter: Target::Unit(UnitId(0)),
                player: aftermine_sim::PlayerId(0),
                launch: at,
                impact: at,
                launched_at: 0,
                arrival: 0,
                damage: 1,
                targets: aftermine_sim::stats::DomainMask::GROUND,
                splash: None,
            });
    }
    let event = aftermine_sim::Event::ShellLanded {
        player: aftermine_sim::PlayerId(0),
        at,
        targets: aftermine_sim::stats::DomainMask::GROUND,
        splash: None,
    };
    game.presentation
        .spawn_fx(&game.state, &[event.clone(), event]);
    let payloads: Vec<_> = game
        .presentation
        .fx
        .iter()
        .filter_map(|fx| {
            if let EffectKind::Impact { payload, .. } = fx.kind {
                Some(payload)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        payloads,
        vec![
            aftermine_sim::ProjectileKind::Missile,
            aftermine_sim::ProjectileKind::Shell
        ]
    );
    assert!(game.presentation.fx_previous.shells.is_empty());
}

#[test]
fn destroyed_upgraded_flak_keeps_its_final_six_round_volley() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.units = vec![aftermine_sim::scenario::UnitSpec {
        player: 1,
        kind: UnitKind::Buzzard,
        x: 13,
        y: 10,
    }];
    scenario.buildings = vec![aftermine_sim::scenario::BuildingSpec {
        player: 0,
        kind: BuildingKind::FlakTurret,
        x: 11,
        y: 10,
    }];
    let mut game =
        crate::game::Game::with_viewport(scenario, macroquad::prelude::vec2(1280.0, 800.0))
            .unwrap();
    let mut value = serde_json::to_value(&*game.state).unwrap();
    value["units"][0]["heading"] = serde_json::json!(128);
    value["buildings"][2]["tier"] = serde_json::json!(1);
    value["buildings"][2]["hp"] = serde_json::json!(1);
    let mut state: aftermine_sim::State = serde_json::from_value(value).unwrap();
    game.replace_state_after_jump(&state);
    let report = state.tick(&[aftermine_sim::PlayerCommand {
        player: aftermine_sim::PlayerId(1),
        command: aftermine_sim::Command::Attack {
            units: vec![UnitId(0)],
            target: Target::Building(BuildingId(2)).into(),
            queue: false,
        },
    }]);
    game.presentation.remember_previous_tick(&game.state);
    game.presentation
        .observe_tick(&state, &report.events, &report.movement);
    assert!(state.building(BuildingId(2)).is_none());
    assert!(report.events.iter().any(|event| matches!(
        event,
        Event::TurretFired {
            turret: BuildingId(2),
            tier: 1,
            ..
        }
    )));
    assert!(game.presentation.fx.iter().any(|effect| matches!(
        effect.kind,
        EffectKind::DirectShot {
            style: ShotStyle::FlakBurst {
                rounds_per_yoke: 3,
                ..
            },
            ..
        }
    )));
}

fn face_south(game: &mut crate::game::Game, id: UnitId) {
    let mut value = serde_json::to_value(&*game.state).unwrap();
    let unit = value["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|unit| unit["id"] == serde_json::json!(id))
        .unwrap();
    unit["heading"] = serde_json::json!(64);
    game.replace_state_after_jump(&serde_json::from_value(value).unwrap());
}

/// Points the gun of the defense `id` along compass bearing `heading`.
fn point_gun(game: &mut crate::game::Game, id: BuildingId, heading: u8) {
    let mut value = serde_json::to_value(&*game.state).unwrap();
    let building = value["buildings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|building| building["id"] == serde_json::json!(id))
        .unwrap();
    building["gun_heading"] = serde_json::json!(heading);
    game.replace_state_after_jump(&serde_json::from_value(value).unwrap());
}

fn defense_tracking_game() -> (crate::game::Game, BuildingId, UnitId) {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario
        .buildings
        .push(aftermine_sim::scenario::BuildingSpec {
            player: 0,
            kind: BuildingKind::Turret,
            x: 11,
            y: 10,
        });
    scenario.units.push(aftermine_sim::scenario::UnitSpec {
        player: 1,
        kind: UnitKind::Harvester,
        x: 14,
        y: 10,
    });
    let game = crate::game::Game::with_viewport(scenario, macroquad::prelude::vec2(1280.0, 800.0))
        .expect("tracking scenario builds");
    let building = own_building(&game, BuildingKind::Turret);
    let target = game
        .state
        .units()
        .iter()
        .find(|unit| unit.tile() == chassis::grid::TilePos::new(14, 10))
        .unwrap()
        .id;
    (game, building, target)
}

#[test]
fn flak_yoke_rounds_switch_with_the_second_muzzle_frame() {
    let delay = |style: Option<ShotStyle>| match style {
        Some(ShotStyle::FlakBurst { yoke_delay, .. }) => yoke_delay.ticks(),
        other => panic!("expected a flak burst, got {other:?}"),
    };
    assert_eq!(
        crate::presentation_animation::FLAKHOUND_REPORT_TICKS / 2.0,
        delay(unit_shot_style(UnitKind::Flakhound))
    );
    for shot in defense_report(BuildingKind::FlakTurret).shots {
        assert_eq!(
            crate::presentation_animation::FLAK_TURRET_REPORT_TICKS / 2.0,
            delay(Some(*shot))
        );
    }
}

#[test]
fn splash_bloom_stays_with_the_one_direct_report_until_arrival() {
    let mut effects = Vec::new();
    push_direct_report(
        &mut effects,
        ShotStyle::FlakBurst {
            yoke_delay: FlakYokeDelay::OneTick,
            rounds_per_yoke: 2,
        },
        Vec2::ZERO,
        Vec2::ONE,
        Some(1.25),
        42,
        None,
    );

    assert_eq!(effects.len(), 1, "one hit creates one flak report");
    assert!(matches!(
        effects[0].kind,
        EffectKind::DirectShot {
            style: ShotStyle::FlakBurst {
                yoke_delay: FlakYokeDelay::OneTick,
                rounds_per_yoke: 2,
            },
            splash: Some(1.25),
            completed_tick: 42,
            ..
        }
    ));
}

#[test]
fn direct_reports_age_on_sim_time_instead_of_wall_time() {
    let shot = Effect {
        kind: EffectKind::DirectShot {
            style: ShotStyle::ForgeSpot,
            from: Vec2::ZERO,
            to: Vec2::ONE,
            splash: None,
            completed_tick: 100,
            surface: None,
            attacker: None,
            impact_sound: None,
        },
        age: 0.0,
    };
    assert_eq!(shot.age_at(100, 0.0), 0.0);
    assert!((shot.age_at(102, 0.5) - 2.5 * crate::game::TICK_DT).abs() < 1.0e-6);
}

#[test]
fn own_sapper_report_survives_its_same_tick_death_and_vision_loss() {
    let scenario = aftermine_sim::Scenario::skirmish();
    let mut game =
        crate::game::Game::with_viewport(scenario, macroquad::prelude::vec2(1280.0, 800.0))
            .expect("Sapper presentation scenario builds");
    let attacker = UnitId(999);
    let at = chassis::grid::TilePos::new(30, 20).center();
    let events = [
        aftermine_sim::Event::AttackHit {
            attacker,
            attacker_kind: UnitKind::Sapper,
            weapon: 0,
            target: Some(Target::Building(BuildingId(999))),
            attacker_pos: at,
            target_pos: at,
        },
        aftermine_sim::Event::UnitDied {
            unit: attacker,
            kind: UnitKind::Sapper,
            player: game.presentation.human,
            pos: at,
            grounded: true,
        },
    ];

    game.presentation.spawn_fx(&game.state, &events);

    assert!(game.presentation.fx.iter().any(|effect| matches!(
        effect.kind,
        EffectKind::SapperDetonation { player, .. } if player == game.presentation.human
    )));
    assert!(
        game.presentation
            .sounds_pending
            .iter()
            .any(|(sound, _)| *sound == SoundKind::DemolitionBoom)
    );
}

#[test]
fn enemy_sapper_report_survives_killing_the_last_local_observer() {
    let scenario = aftermine_sim::Scenario::skirmish();
    let mut game =
        crate::game::Game::with_viewport(scenario, macroquad::prelude::vec2(1280.0, 800.0))
            .expect("Sapper presentation scenario builds");
    let attacker = UnitId(998);
    let victim = UnitId(999);
    let at = chassis::grid::TilePos::new(30, 20).center();
    let events = [
        aftermine_sim::Event::AttackHit {
            attacker,
            attacker_kind: UnitKind::Sapper,
            weapon: 0,
            target: Some(Target::Unit(victim)),
            attacker_pos: at,
            target_pos: at,
        },
        aftermine_sim::Event::UnitDied {
            unit: attacker,
            kind: UnitKind::Sapper,
            player: aftermine_sim::PlayerId(1),
            pos: at,
            grounded: true,
        },
        aftermine_sim::Event::UnitDied {
            unit: victim,
            kind: UnitKind::Sentinel,
            player: game.presentation.human,
            pos: at,
            grounded: true,
        },
    ];

    game.presentation.spawn_fx(&game.state, &events);

    assert!(
        game.presentation
            .sounds_pending
            .iter()
            .any(|(sound, _)| *sound == SoundKind::DemolitionBoom),
        "the witnessed demolition must not become silent after its last observer dies"
    );
    assert!(game.presentation.fx.iter().any(|effect| matches!(
        effect.kind,
        EffectKind::SapperDetonation {
            source_witnessed: false,
            impact_witnessed: true,
            ..
        }
    )));
}

#[test]
fn final_volley_drains_after_the_simulation_stops() {
    let mut game = crate::game::Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        macroquad::prelude::vec2(1280.0, 800.0),
    )
    .expect("skirmish builds");
    issue_tick(&mut game, aftermine_sim::Command::Surrender);
    assert!(game.state.result().is_some());

    let completed_tick = game.state.current_tick();
    game.presentation.fx.push(Effect {
        kind: EffectKind::DirectShot {
            style: ShotStyle::ForgeSpot,
            from: Vec2::ZERO,
            to: Vec2::ONE,
            splash: None,
            completed_tick,
            surface: None,
            attacker: None,
            impact_sound: None,
        },
        age: 0.0,
    });
    game.update_fx(ShotStyle::ForgeSpot.life() + 0.01);
    assert!(game.presentation.fx.is_empty());
}

#[test]
fn only_bombard_and_bastion_use_real_shell_entities() {
    let units = [
        UnitKind::Harvester,
        UnitKind::Sentinel,
        UnitKind::Scuttler,
        UnitKind::Lancer,
        UnitKind::Bombard,
        UnitKind::Flakhound,
        UnitKind::Buzzard,
        UnitKind::Talon,
    ];
    let unit_shells: Vec<_> = units
        .into_iter()
        .filter(|kind| {
            kind.stats()
                .weapons
                .iter()
                .any(|weapon| weapon.projectile.is_some())
        })
        .collect();
    assert_eq!(unit_shells, vec![UnitKind::Bombard]);

    let buildings = [
        BuildingKind::Foundry,
        BuildingKind::Turret,
        BuildingKind::Fabricator,
        BuildingKind::FlakTurret,
        BuildingKind::Bastion,
        BuildingKind::Array,
        BuildingKind::Reclaimer,
        BuildingKind::RepairBay,
    ];
    let building_shells: Vec<_> = buildings
        .into_iter()
        .filter(|kind| {
            kind.base_stats()
                .weapons
                .iter()
                .any(|weapon| weapon.projectile.is_some())
        })
        .collect();
    assert_eq!(building_shells, vec![BuildingKind::Bastion]);
}

#[test]
fn generic_combatants_keep_the_generic_report() {
    assert_eq!(
        unit_fire_sound(UnitKind::Harvester),
        None,
        "an unarmed worker has no report"
    );
    assert_eq!(
        unit_fire_sound(UnitKind::Maw),
        None,
        "the Maw's drum is heard as a loop"
    );
    assert_eq!(defense_report(BuildingKind::Turret).sound, SoundKind::Laser);
}

#[test]
fn artillery_launch_audio_respects_sight_and_allegiance() {
    let bombard = Target::Unit(UnitId(4));
    assert_eq!(
        shell_launch_audio(
            bombard,
            Some(UnitKind::Bombard),
            AllegianceCue::Hostile,
            true,
            true
        ),
        Some((SoundKind::BombardFire, ShellSoundAnchor::Muzzle))
    );
    assert_eq!(
        shell_launch_audio(
            bombard,
            Some(UnitKind::Bombard),
            AllegianceCue::Hostile,
            false,
            true
        ),
        Some((SoundKind::ArtilleryLaunch, ShellSoundAnchor::Impact))
    );
    assert_eq!(
        shell_launch_audio(
            bombard,
            Some(UnitKind::Bombard),
            AllegianceCue::Hostile,
            false,
            false
        ),
        None
    );
    assert_eq!(
        shell_launch_audio(
            bombard,
            Some(UnitKind::Bombard),
            AllegianceCue::Ally,
            false,
            true
        ),
        None,
        "a fogged allied shell must not sound like an incoming threat"
    );
    assert_eq!(
        shell_launch_audio(
            bombard,
            Some(UnitKind::Bombard),
            AllegianceCue::Mine,
            false,
            false
        ),
        Some((SoundKind::BombardFire, ShellSoundAnchor::Muzzle)),
        "the local gun remains audible without revealing another seat"
    );
}

#[test]
fn every_projectile_shooter_launches_with_its_own_report() {
    let shooter = Target::Unit(UnitId(4));
    for (kind, report) in [
        (UnitKind::Bombard, SoundKind::BombardFire),
        (UnitKind::Avalanche, SoundKind::AvalancheFire),
        (UnitKind::Condor, SoundKind::BombRelease),
    ] {
        assert_eq!(
            shell_launch_audio(shooter, Some(kind), AllegianceCue::Mine, true, true),
            Some((report, ShellSoundAnchor::Muzzle)),
            "{kind:?}"
        );
    }
    assert_eq!(
        shell_fire_sound(Target::Unit(UnitId(4))),
        SoundKind::BombardFire
    );
    assert_eq!(
        shell_fire_sound(Target::Building(BuildingId(7))),
        SoundKind::BastionFire
    );
}

#[test]
fn shot_visuals_begin_at_the_authored_muzzle_not_chassis_center() {
    let from = macroquad::prelude::vec2(2.0, 3.0);
    let to = macroquad::prelude::vec2(12.0, 3.0);
    assert_eq!(
        visual_shot_origin(from, to, 0.38),
        macroquad::prelude::vec2(2.38, 3.0)
    );
    assert_eq!(visual_shot_origin(from, from, 0.38), from);
    let buzzard_muzzle = 38.0 / 128.0 * crate::render::unit_draw_scale(UnitKind::Buzzard);
    assert_eq!(
        unit_muzzle_reach(UnitKind::Buzzard).unwrap(),
        buzzard_muzzle
    );
    let origin = unit_shot_origin(UnitKind::Buzzard, from, to);
    assert!((origin.x - (from.x + buzzard_muzzle)).abs() < 1e-5);
    assert!((origin.y - (from.y - 0.18)).abs() < 1e-5);
    assert_eq!(
        unit_shot_origin(UnitKind::Talon, from, to).y,
        from.y - crate::render::air_presentation(UnitKind::Talon, 1.0).2
    );
    let warden_muzzle = 46.0 / 128.0 * crate::render::unit_draw_scale(UnitKind::Warden);
    assert!((unit_muzzle_reach(UnitKind::Warden).unwrap() - warden_muzzle).abs() < 0.002);
    assert_eq!(
        unit_muzzle_reach(UnitKind::Breaker).unwrap(),
        40.0 / 128.0 * crate::render::unit_draw_scale(UnitKind::Breaker)
    );
}

#[test]
fn defense_mount_turns_with_the_simulated_gun() {
    let (mut game, building, _) = defense_tracking_game();
    point_gun(&mut game, building, 128);
    game.presentation.remember_previous_tick(&game.state);
    game.state.tick(&[]);
    let traverse = BuildingKind::Turret.base_stats().traverse;
    assert_eq!(
        game.state.building(building).unwrap().gun_heading,
        Some(128 - traverse),
        "the gun turns toward the Harvester to its east"
    );
    let b = game.state.building(building).unwrap();
    let bearing = |step: f32| step * std::f32::consts::TAU / 256.0 + std::f32::consts::FRAC_PI_2;
    let drawn = |alpha| game.presentation.draw_gun_heading(b, alpha);
    assert!((drawn(0.0) - bearing(128.0)).abs() < 1e-5);
    assert!((drawn(0.5) - bearing(128.0 - f32::from(traverse) / 2.0)).abs() < 1e-5);
    assert!((drawn(1.0) - bearing(f32::from(128 - traverse))).abs() < 1e-5);
}

#[test]
fn a_bastion_mount_bears_on_its_shot_on_the_launch_frame() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario
        .buildings
        .push(aftermine_sim::scenario::BuildingSpec {
            player: 0,
            kind: BuildingKind::Bastion,
            x: 11,
            y: 10,
        });
    scenario.units.push(aftermine_sim::scenario::UnitSpec {
        player: 1,
        kind: UnitKind::Harvester,
        x: 16,
        y: 10,
    });
    let mut game =
        crate::game::Game::with_viewport(scenario, macroquad::prelude::vec2(1280.0, 800.0))
            .expect("tracking scenario builds");
    let shooter = own_building(&game, BuildingKind::Bastion);
    let target = game
        .state
        .units()
        .iter()
        .find(|unit| unit.tile() == chassis::grid::TilePos::new(16, 10))
        .unwrap()
        .id;
    face_south(&mut game, target);
    let toward = chassis::compass::heading_of(
        game.state.unit(target).unwrap().pos - game.state.building(shooter).unwrap().center(),
    );
    point_gun(&mut game, shooter, toward);
    game.presentation.remember_previous_tick(&game.state);
    let report = game.state.tick(&[aftermine_sim::PlayerCommand {
        player: aftermine_sim::PlayerId(1),
        command: aftermine_sim::Command::Run {
            units: vec![target],
            goal: chassis::grid::TilePos::new(16, 14),
            queue: false,
        },
    }]);
    let (from, to) = report
        .events
        .iter()
        .find_map(|event| match event {
            aftermine_sim::Event::ShellLaunched {
                shooter: Target::Building(id),
                from,
                to,
                ..
            } if *id == shooter => Some((*from, *to)),
            _ => None,
        })
        .expect("the Bastion launches while its target begins moving");
    assert!(game.state.building(shooter).unwrap().cooldown > 0);
    assert!(
        game.my_vision()
            .visible(game.state.unit(target).unwrap().tile())
    );
    let expected = world_vec(to) - world_vec(from);
    let expected_angle = expected.y.atan2(expected.x) + std::f32::consts::FRAC_PI_2;
    let current = world_vec(game.state.unit(target).unwrap().pos) - world_vec(from);
    let current_angle = current.y.atan2(current.x) + std::f32::consts::FRAC_PI_2;
    assert!((expected_angle - current_angle).abs() > 1e-4);

    game.presentation.spawn_fx(&game.state, &report.events);
    let angle = game
        .presentation
        .draw_gun_heading(game.state.building(shooter).unwrap(), 1.0);
    let off = (angle - expected_angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    assert!(
        off.abs() <= 3.0 * std::f32::consts::TAU / 256.0,
        "the mount stands within the firing tolerance of the shot: {off}"
    );
}

#[test]
fn ground_kills_scatter_debris_and_air_kills_fall() {
    crate::render::set_reduced_motion(false);
    let mut game = crate::game::Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        macroquad::prelude::vec2(1280.0, 800.0),
    )
    .expect("embedded skirmish builds");
    let at = chassis::fx::Vec2Fx {
        x: chassis::fx::Fx::from_num(5),
        y: chassis::fx::Fx::from_num(5),
    };
    game.presentation.spawn_fx(
        &game.state,
        &[aftermine_sim::Event::UnitDied {
            unit: aftermine_sim::UnitId(7),
            kind: UnitKind::Sentinel,
            player: aftermine_sim::PlayerId(1),
            pos: at,
            grounded: true,
        }],
    );
    assert!(
        game.presentation
            .fx
            .iter()
            .any(|e| matches!(e.kind, EffectKind::Debris { seed: 7, .. })),
        "a ground kill scatters shards seeded by the casualty"
    );
    game.presentation.fx.clear();
    game.presentation.spawn_fx(
        &game.state,
        &[aftermine_sim::Event::UnitDied {
            unit: aftermine_sim::UnitId(8),
            kind: UnitKind::Buzzard,
            player: aftermine_sim::PlayerId(1),
            pos: at,
            grounded: false,
        }],
    );
    assert!(
        game.presentation
            .fx
            .iter()
            .any(|e| matches!(e.kind, EffectKind::Falling { .. })),
        "a flyer tells its death with the fall"
    );
    assert!(
        !game
            .presentation
            .fx
            .iter()
            .any(|e| matches!(e.kind, EffectKind::Debris { .. })),
        "no double story for one death"
    );
    game.presentation.fx.clear();
    game.presentation.spawn_fx(
        &game.state,
        &[aftermine_sim::Event::UnitDied {
            unit: aftermine_sim::UnitId(9),
            kind: UnitKind::Condor,
            player: aftermine_sim::PlayerId(1),
            pos: at,
            grounded: true,
        }],
    );
    assert!(
        game.presentation
            .fx
            .iter()
            .any(|e| matches!(e.kind, EffectKind::Debris { seed: 9, .. })),
        "a parked airframe has no altitude to fall from"
    );
    assert!(
        !game
            .presentation
            .fx
            .iter()
            .any(|e| matches!(e.kind, EffectKind::Falling { .. })),
        "no fall for a body already on the ground"
    );
}

#[test]
fn ranged_reports_retain_unit_contacts_through_lethal_hits() {
    for kind in [
        UnitKind::Sentinel,
        UnitKind::Lancer,
        UnitKind::Buzzard,
        UnitKind::Warden,
        UnitKind::Breaker,
    ] {
        let scenario = sandbox(
            30,
            22,
            2,
            &[(0, kind, 10, 10), (1, UnitKind::Excavator, 14, 10)],
            &[],
        );
        let mut game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
        let mut wire = serde_json::to_value(&*game.state).unwrap();
        wire["units"][1]["hp"] = serde_json::json!(1);
        game.replace_state_after_jump(&serde_json::from_value(wire).unwrap());
        game.pending.push(aftermine_sim::PlayerCommand {
            player: aftermine_sim::PlayerId(0),
            command: aftermine_sim::Command::Attack {
                units: vec![UnitId(0)],
                target: Target::Unit(UnitId(1)).into(),
                queue: false,
            },
        });
        for _ in 0..160 {
            game.present_ticks(1);
            if game.state.unit(UnitId(1)).is_none() {
                break;
            }
        }
        assert!(
            game.state.unit(UnitId(1)).is_none(),
            "{kind:?} lands its hit"
        );
        assert!(
            game.presentation.fx.iter().any(|effect| matches!(
                effect.kind,
                EffectKind::DirectShot {
                    surface: Some(HitSurface::Unit(UnitHit { id: UnitId(1), .. })),
                    ..
                }
            )),
            "{kind:?} retains the removed body's contact"
        );
    }
}

#[test]
fn bomb_contacts_preserve_ground_spread_and_use_simulation_time() {
    let scenario = sandbox(
        36,
        24,
        2,
        &[
            (0, UnitKind::Condor, 12, 11),
            (0, UnitKind::Harvester, 17, 15),
        ],
        &[(1, BuildingKind::Fabricator, 17, 10)],
    );
    let mut game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
    // The Condor's own bomb lands on the footprint; two more already fall
    // on open ground either side of it.
    let condor = game.state.units()[0].clone();
    let strays: Vec<_> = [(15, 11, 4), (21, 11, 5)]
        .into_iter()
        .map(|(x, y, arrival)| aftermine_sim::state::Shell {
            kind: aftermine_sim::ProjectileKind::Bomb,
            player: condor.player,
            shooter: Target::Unit(condor.id),
            launch: condor.pos,
            impact: chassis::grid::TilePos::new(x, y).center(),
            launched_at: 0,
            arrival,
            damage: 1,
            targets: aftermine_sim::stats::DomainMask::GROUND,
            splash: None,
        })
        .collect();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    wire["shells"] = serde_json::json!(strays);
    game.replace_state_after_jump(&serde_json::from_value(wire).unwrap());
    game.pending.push(aftermine_sim::PlayerCommand {
        player: aftermine_sim::PlayerId(0),
        command: aftermine_sim::Command::Attack {
            units: vec![UnitId(0)],
            target: Target::Building(BuildingId(0)).into(),
            queue: false,
        },
    });
    let mut arrivals = Vec::new();
    for _ in 0..180 {
        let events = game.present_ticks(1);
        for event in events {
            if let Event::ShellLanded { at, .. } = event {
                let at = world_vec(at);
                let effect = game
                    .presentation
                    .fx
                    .iter()
                    .rev()
                    .find(|fx| matches!(fx.kind, EffectKind::Impact { at:p, .. } if p == at))
                    .unwrap();
                let EffectKind::Impact {
                    surface, payload, ..
                } = effect.kind
                else {
                    unreachable!()
                };
                let inside = at.x >= 17. && at.x <= 19. && at.y >= 10. && at.y <= 12.;
                assert_eq!(
                    surface.is_some(),
                    inside,
                    "a ground bomb cannot acquire building contact: {at:?}"
                );
                assert_eq!(payload, aftermine_sim::ProjectileKind::Bomb);
                assert_eq!(effect.age_at(game.state.current_tick(), 0.), 0.);
                arrivals.push(at);
            }
        }
        if arrivals.len() == 3 {
            break;
        }
    }
    assert_eq!(arrivals.len(), 3);
    assert!(arrivals.iter().any(|at| at.x < 17.));
    assert!(arrivals.iter().any(|at| at.x > 19.));
    assert!(arrivals.iter().any(|at| (17.0..=19.0).contains(&at.x)));
    let tick = game.state.current_tick();
    let before = game
        .presentation
        .fx
        .iter()
        .find(|fx| matches!(fx.kind, EffectKind::Impact { .. }))
        .unwrap()
        .age_at(tick, 0.);
    game.update_fx(0.5);
    let after = game
        .presentation
        .fx
        .iter()
        .find(|fx| matches!(fx.kind, EffectKind::Impact { .. }))
        .unwrap()
        .age_at(tick, 0.);
    assert_eq!(before, after, "wall time cannot advance a paused impact");
}
#[test]
fn checkpoint_projectiles_recover_unit_contacts_without_launch_history() {
    for kind in [UnitKind::Bombard, UnitKind::Avalanche, UnitKind::Condor] {
        let scenario = sandbox(
            36,
            24,
            2,
            &[
                (0, kind, 12, 11),
                (0, UnitKind::Harvester, 17, 15),
                (1, UnitKind::Excavator, 17, 11),
            ],
            &[],
        );
        let mut game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
        game.pending.push(aftermine_sim::PlayerCommand {
            player: game.presentation.human,
            command: aftermine_sim::Command::Attack {
                units: vec![UnitId(0)],
                target: Target::Unit(UnitId(2)).into(),
                queue: false,
            },
        });
        for _ in 0..200 {
            game.present_ticks(1);
            if !game.state.shells().is_empty() {
                break;
            }
        }
        assert!(!game.state.shells().is_empty(), "{kind:?} launched");
        let mut restored = crate::game::checkpoint::tests::reloaded(&game);
        assert_eq!(game.state.hash(), restored.state.hash());
        assert_eq!(
            restored.recorder.commands.len(),
            game.recorder.commands.len(),
            "the record keeps the launch order; presentation does not replay it"
        );
        assert!(
            restored
                .presentation
                .projectile_releases
                .flight(restored.state.shells(), 0)
                .is_none()
        );
        let mut hit_unit = false;
        for _ in 0..80 {
            let before = game.present_ticks(1);
            let after = restored.present_ticks(1);
            assert_eq!(before, after);
            assert_eq!(game.state.hash(), restored.state.hash());
            for effect in &restored.presentation.fx {
                if let EffectKind::Impact {
                    surface: Some(HitSurface::Unit(hit)),
                    ..
                } = effect.kind
                {
                    assert_eq!(hit.id, UnitId(2));
                    hit_unit = true;
                }
            }
            if game.state.shells().is_empty() {
                break;
            }
        }
        assert!(
            hit_unit,
            "{kind:?} restored landing retained a unit recipient"
        );
    }
}

#[test]
fn lethal_hit_retains_the_moving_body_frame() {
    let scenario = sandbox(
        36,
        24,
        2,
        &[
            (0, UnitKind::Lancer, 10, 10),
            (1, UnitKind::Scuttler, 13, 10),
        ],
        &[],
    );
    let mut game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    wire["units"][1]["hp"] = serde_json::json!(1);
    wire["units"][0]["cooldowns"][0] = serde_json::json!(10);
    game.replace_state_after_jump(&serde_json::from_value(wire).unwrap());
    game.pending.push(aftermine_sim::PlayerCommand {
        player: aftermine_sim::PlayerId(1),
        command: aftermine_sim::Command::Run {
            units: vec![UnitId(1)],
            goal: chassis::grid::TilePos::new(25, 10),
            queue: false,
        },
    });
    game.present_ticks(6);
    game.issue(aftermine_sim::Command::Attack {
        units: vec![UnitId(0)],
        target: Target::Unit(UnitId(1)).into(),
        queue: false,
    });
    for _ in 0..160 {
        let unit = game.state.unit(UnitId(1)).unwrap();
        let animation = crate::render::unit_animation(&game.presentation, &game.state, unit);
        let expected = crate::render::UnitSpriteFrame::capture(unit.kind, animation);
        let mut idle = animation;
        idle.locomotion = crate::presentation_animation::LocomotionState::Rest;
        game.present_ticks(1);
        if game.state.unit(UnitId(1)).is_none() {
            let hit = game
                .presentation
                .fx
                .iter()
                .find_map(|effect| match effect.kind {
                    EffectKind::DirectShot {
                        surface: Some(HitSurface::Unit(hit)),
                        ..
                    } if hit.id == UnitId(1) => Some(hit),
                    _ => None,
                })
                .unwrap();
            assert_eq!(hit.frame, expected);
            assert_ne!(
                hit.frame,
                crate::render::UnitSpriteFrame::capture(UnitKind::Scuttler, idle)
            );
            return;
        }
    }
    panic!("Lancer did not reach the moving target");
}

fn mantle_interception_game() -> Game {
    let scenario = sandbox(
        40,
        24,
        2,
        &[
            (0, UnitKind::Mantle, 10, 10),
            (1, UnitKind::Bombard, 18, 10),
        ],
        &[],
    );
    Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap()
}

#[test]
fn simultaneous_interceptions_use_three_emitters_and_hold_while_paused() {
    let mut game = mantle_interception_game();
    let shells: Vec<_> = [
        aftermine_sim::ProjectileKind::Shell,
        aftermine_sim::ProjectileKind::Missile,
        aftermine_sim::ProjectileKind::Bomb,
    ]
    .into_iter()
    .map(|kind| aftermine_sim::state::Shell {
        kind,
        shooter: Target::Unit(UnitId(1)),
        player: aftermine_sim::PlayerId(1),
        launch: chassis::grid::TilePos::new(14, 10).center(),
        impact: chassis::grid::TilePos::new(10, 10).center(),
        launched_at: 0,
        arrival: 20,
        damage: 20,
        targets: aftermine_sim::stats::DomainMask::GROUND,
        splash: None,
    })
    .collect();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    wire["shells"] = serde_json::to_value(shells).unwrap();
    game.state.0 = std::sync::Arc::new(serde_json::from_value(wire).unwrap());
    game.present_ticks(1);
    assert_eq!(
        game.state
            .unit(UnitId(0))
            .unwrap()
            .point_defense
            .unwrap()
            .charges,
        0
    );
    let origins: Vec<_> = game
        .presentation
        .fx
        .iter()
        .filter_map(|fx| match fx.kind {
            EffectKind::Intercept {
                emitter,
                emitter_seen,
                flight,
                impact_witnessed,
                ..
            } => {
                assert!(flight.is_some());
                assert!(impact_witnessed);
                emitter_seen.then_some(emitter)
            }
            _ => None,
        })
        .collect();
    assert_eq!(origins.len(), 3);
    assert!(origins[0].distance(origins[1]) > 0.05);
    assert!(origins[1].distance(origins[2]) > 0.05);
    let tick = game.state.current_tick();
    let ages: Vec<_> = game
        .presentation
        .fx
        .iter()
        .map(|fx| fx.age_at(tick, 0.0))
        .collect();
    game.update_fx(1.0);
    assert_eq!(
        ages,
        game.presentation
            .fx
            .iter()
            .map(|fx| fx.age_at(tick, 0.0))
            .collect::<Vec<_>>()
    );
    game.present_ticks(6);
    game.update_fx(0.0);
    assert_eq!(
        game.presentation
            .fx
            .iter()
            .filter(|fx| matches!(fx.kind, EffectKind::Intercept { .. }))
            .count(),
        3
    );
    game.present_ticks(4);
    game.update_fx(0.0);
    assert!(
        !game
            .presentation
            .fx
            .iter()
            .any(|fx| matches!(fx.kind, EffectKind::Intercept { .. }))
    );
}

#[test]
fn intercepted_own_shell_keeps_a_fogged_defender_unseen() {
    let mut game = mantle_interception_game();
    let at = chassis::grid::TilePos::new(30, 20).center();
    let event = Event::ShellIntercepted {
        defender: UnitId(99),
        defender_player: aftermine_sim::PlayerId(1),
        defender_pos: at,
        player: aftermine_sim::PlayerId(0),
        shooter: Target::Unit(UnitId(0)),
        kind: aftermine_sim::ProjectileKind::Shell,
        at,
        impact: at,
        arrival: 20,
    };
    game.presentation.spawn_fx(&game.state, &[event]);
    assert!(matches!(
        game.presentation.fx.last().unwrap().kind,
        EffectKind::Intercept {
            emitter_seen: false,
            impact_witnessed: true,
            ..
        }
    ));
    let zaps: Vec<_> = game
        .presentation
        .sounds_pending
        .iter()
        .filter(|(sound, _)| *sound == SoundKind::InterceptZap)
        .collect();
    assert_eq!(
        zaps,
        [&(SoundKind::InterceptZap, Some(world_vec(at)))],
        "an unseen emitter is heard where the seen shell dissolves"
    );
}

#[test]
fn an_interception_seen_at_neither_end_is_silent() {
    let mut game = mantle_interception_game();
    let at = chassis::grid::TilePos::new(30, 20).center();
    let event = Event::ShellIntercepted {
        defender: UnitId(99),
        defender_player: aftermine_sim::PlayerId(1),
        defender_pos: at,
        player: aftermine_sim::PlayerId(1),
        shooter: Target::Unit(UnitId(1)),
        kind: aftermine_sim::ProjectileKind::Shell,
        at,
        impact: at,
        arrival: 20,
    };
    game.presentation.spawn_fx(&game.state, &[event]);
    assert!(
        !game
            .presentation
            .sounds_pending
            .iter()
            .any(|(sound, _)| *sound == SoundKind::InterceptZap)
    );
}

#[test]
fn a_seen_emitter_zaps_once_per_shell_it_stops() {
    let mut game = mantle_interception_game();
    let at = chassis::grid::TilePos::new(10, 10).center();
    let event = Event::ShellIntercepted {
        defender: UnitId(0),
        defender_player: aftermine_sim::PlayerId(0),
        defender_pos: at,
        player: aftermine_sim::PlayerId(1),
        shooter: Target::Unit(UnitId(1)),
        kind: aftermine_sim::ProjectileKind::Shell,
        at,
        impact: at,
        arrival: 20,
    };
    game.presentation
        .spawn_fx(&game.state, &[event.clone(), event]);
    let zaps: Vec<_> = game
        .presentation
        .sounds_pending
        .iter()
        .filter(|(sound, _)| *sound == SoundKind::InterceptZap)
        .collect();
    assert_eq!(zaps.len(), 2);
    assert!(zaps.iter().all(|(_, pos)| *pos == Some(world_vec(at))));
}

#[test]
fn mantle_emitter_origins_rotate_with_the_chassis() {
    let center = Vec2::new(10.0, 10.0);
    for slot in 0..3 {
        let north = mantle_emitter(center, 0.0, slot) - center;
        let south = mantle_emitter(center, std::f32::consts::PI, slot) - center;
        assert!((north + south).length() < 0.0001);
        assert!(north.y < 0.0);
    }
}

/// `game` advanced `ticks` with no commands.
fn advance(game: &mut Game, ticks: u32) {
    let mut state = (*game.state.0).clone();
    for _ in 0..ticks {
        state.tick(&[]);
    }
    game.state.0 = std::sync::Arc::new(state);
}

#[test]
fn an_interception_sounds_when_the_interceptor_reaches_the_warhead() {
    let mut game = mantle_interception_game();
    advance(&mut game, 20);
    let at = chassis::grid::TilePos::new(10, 10).center();
    let event = Event::WarheadIntercepted {
        warhead: aftermine_sim::WarheadId(0),
        player: aftermine_sim::PlayerId(1),
        battery: BuildingId(99),
        battery_player: aftermine_sim::PlayerId(0),
        pod: 1,
        at,
        impact: at,
    };
    game.presentation.spawn_fx(&game.state, &[event]);
    let heard = |game: &Game| {
        game.presentation
            .sounds_pending
            .iter()
            .filter(|(sound, _)| *sound == SoundKind::Interception)
            .count()
    };
    assert_eq!(heard(&game), 0, "silent until the meeting in the sky");
    game.presentation.update_fx(&game.state, 0.0);
    assert_eq!(heard(&game), 0);
    advance(&mut game, 9);
    game.presentation.update_fx(&game.state, 0.0);
    assert_eq!(
        heard(&game),
        1,
        "the burst sounds once the interceptor arrives"
    );
    game.presentation.update_fx(&game.state, 0.0);
    assert_eq!(heard(&game), 1, "and only once");
    assert!(
        game.presentation
            .sounds_pending
            .iter()
            .any(|(sound, pos)| *sound == SoundKind::Interception && *pos == Some(world_vec(at)))
    );
}

#[test]
fn a_sky_burst_between_enemies_over_fog_plays_set_back() {
    let mut game = mantle_interception_game();
    advance(&mut game, 20);
    let tile = chassis::grid::TilePos::new(38, 22);
    assert!(!game.my_vision().visible(tile));
    let at = tile.center();
    let burst = |battery_player| Event::WarheadIntercepted {
        warhead: aftermine_sim::WarheadId(0),
        player: aftermine_sim::PlayerId(1),
        battery: BuildingId(99),
        battery_player: aftermine_sim::PlayerId(battery_player),
        pod: 1,
        at,
        impact: at,
    };
    game.presentation
        .spawn_fx(&game.state, &[burst(1), burst(0)]);
    advance(&mut game, 9);
    game.presentation.update_fx(&game.state, 0.0);
    assert_eq!(
        game.presentation.fogged_blasts,
        [(SoundKind::Interception, world_vec(at))],
        "two enemies meeting over fog"
    );
    assert!(
        game.presentation
            .sounds_pending
            .contains(&(SoundKind::Interception, Some(world_vec(at)))),
        "this seat's own battery"
    );
}

#[test]
fn a_hostile_warhead_warns_once_with_its_own_protected_cue() {
    let mut game = mantle_interception_game();
    game.presentation.raise_warhead_alert(Vec2::new(10.0, 10.0));
    game.presentation.raise_warhead_alert(Vec2::new(10.5, 10.5));
    let cues: Vec<_> = game
        .presentation
        .sounds_pending
        .iter()
        .map(|(sound, _)| *sound)
        .collect();
    assert_eq!(
        cues,
        [SoundKind::IncomingWarning, SoundKind::IncomingWarning],
        "each warhead warns, past the under-attack gate, never as the plain alert"
    );
    assert_eq!(game.presentation.alerts.len(), 2);
}

#[test]
fn a_forecast_interceptor_leaves_ahead_and_meets_the_warhead_at_its_stop() {
    let scenario = sandbox(
        70,
        20,
        2,
        &[],
        &[
            (0, BuildingKind::Spire, 4, 8),
            (1, BuildingKind::Lattice, 50, 8),
            (1, BuildingKind::Array, 30, 2),
        ],
    );
    let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    for b in wire["buildings"].as_array_mut().unwrap() {
        match b["kind"].as_str() {
            Some("spire") => b["magazine"] = serde_json::json!({"loaded": 1, "autofill": false}),
            Some("lattice") => b["magazine"] = serde_json::json!({"loaded": 2, "autofill": true}),
            _ => {}
        }
    }
    let state: aftermine_sim::State = serde_json::from_value(wire).unwrap();
    game.replace_state_after_jump(&state);
    let spire = own_building(&game, BuildingKind::Spire);
    game.issue(aftermine_sim::Command::Launch {
        building: spire,
        target: chassis::grid::TilePos::new(56, 9),
    });
    let mut first = None;
    for _ in 0..400 {
        game.do_tick();
        if let Some(launch) = game.presentation.prelaunches.first() {
            first.get_or_insert(*launch);
        }
        if game
            .presentation
            .fx
            .iter()
            .any(|fx| matches!(fx.kind, EffectKind::Interception { .. }))
        {
            break;
        }
    }
    let first = first.expect("the pod started ahead of the stop");
    let stop = first.stop;
    assert!(
        stop - first.created >= INTERCEPT_LEAD_TICKS - 1.0,
        "the lock-on leaves the pod its whole lead"
    );
    assert_eq!(
        first.path.launch,
        stop - INTERCEPT_FLIGHT_TICKS,
        "it climbs for its full flight"
    );
    assert_eq!(
        (game.state.current_tick() - 1) as f32,
        stop,
        "it met on the forecast tick"
    );
    assert!(game.presentation.prelaunches.is_empty());
    let fx = game
        .presentation
        .fx
        .iter()
        .find(|fx| matches!(fx.kind, EffectKind::Interception { .. }))
        .unwrap();
    assert!(
        matches!(fx.kind, EffectKind::Interception { contact_tick, path: Some(_), .. } if contact_tick == stop),
        "the noses meet at the stop itself"
    );
}

#[test]
fn only_the_warheads_owner_is_told_it_was_intercepted() {
    let mut game = mantle_interception_game();
    advance(&mut game, 20);
    let at = chassis::grid::TilePos::new(10, 10).center();
    let stop = |warhead_player: u8, battery_player: u8| Event::WarheadIntercepted {
        warhead: aftermine_sim::WarheadId(0),
        player: aftermine_sim::PlayerId(warhead_player),
        battery: BuildingId(99),
        battery_player: aftermine_sim::PlayerId(battery_player),
        pod: 1,
        at,
        impact: at,
    };
    let told = |game: &Game| {
        game.presentation
            .toasts
            .iter()
            .any(|toast| toast.text == "Warhead intercepted")
    };
    let human = game.presentation.human.0;
    let other = 1 - human;
    game.presentation
        .spawn_fx(&game.state, &[stop(other, human)]);
    assert!(!told(&game), "the defender is not told");
    game.presentation
        .spawn_fx(&game.state, &[stop(human, other)]);
    assert!(told(&game), "the attacker is");
}

#[test]
fn piledriver_audio_follows_visible_mechanisms_once_per_transition() {
    for (visible, fog_lifted) in [(true, false), (false, false), (false, true)] {
        let scenario = sandbox(
            40,
            28,
            3,
            &[
                (0, UnitKind::Piledriver, 12, 14),
                (1, UnitKind::Breaker, 19, 14),
            ],
            &[],
        );
        let mut game = Game::with_viewport(scenario, Vec2::new(1280., 800.)).unwrap();
        if !visible {
            game.presentation.human = aftermine_sim::PlayerId(2);
        }
        game.presentation.overlay = fog_lifted;
        let kinds = [
            SoundKind::PiledriverDeploy,
            SoundKind::PiledriverFire,
            SoundKind::PiledriverImpact,
            SoundKind::PiledriverFold,
        ];
        let mut counts = [0; 4];
        for tick in 0..160 {
            if tick == 115 {
                game.stage(aftermine_sim::PlayerCommand {
                    player: aftermine_sim::PlayerId(0),
                    command: aftermine_sim::Command::Run {
                        units: vec![UnitId(0)],
                        goal: chassis::grid::TilePos::new(13, 17),
                        queue: false,
                    },
                });
            }
            game.do_tick();
            game.update_fx(crate::game::TICK_DT);
            for (kind, _) in game.presentation.sounds_pending.drain(..) {
                if let Some(index) = kinds.iter().position(|candidate| *candidate == kind) {
                    counts[index] += 1;
                }
            }
        }
        assert_eq!(
            counts,
            if visible || fog_lifted {
                [1; 4]
            } else {
                [0; 4]
            },
            "visible={visible}, fog_lifted={fog_lifted}"
        );
    }
}

#[test]
fn piledriver_impact_waits_for_visual_contact_and_clears_on_seek() {
    let mut game =
        Game::with_viewport(aftermine_sim::Scenario::skirmish(), Vec2::new(1280., 800.)).unwrap();
    let at = game.state.units()[0].pos;
    let event = Event::AttackHit {
        attacker: UnitId(999),
        attacker_kind: UnitKind::Piledriver,
        weapon: 0,
        target: None,
        attacker_pos: at,
        target_pos: at,
    };
    game.presentation
        .spawn_fx(&game.state, std::slice::from_ref(&event));
    assert_eq!(
        game.presentation.sounds_pending,
        vec![(SoundKind::PiledriverFire, Some(world_vec(at)))]
    );
    game.presentation.sounds_pending.clear();
    game.update_fx(1.0);
    assert!(
        game.presentation.sounds_pending.is_empty(),
        "pause must not advance impact audio"
    );
    for _ in 0..2 {
        game.state.tick(&[]);
    }
    game.presentation.set_tick_fraction(0.8);
    game.update_fx(0.0);
    assert!(game.presentation.sounds_pending.is_empty());
    game.presentation.set_tick_fraction(0.9);
    game.update_fx(0.0);
    assert_eq!(
        game.presentation.sounds_pending,
        vec![(SoundKind::PiledriverImpact, Some(world_vec(at)))]
    );
    game.presentation.sounds_pending.clear();
    game.update_fx(0.0);
    assert!(
        game.presentation.sounds_pending.is_empty(),
        "one impact per shot"
    );
    game.presentation.spawn_fx(&game.state, &[event]);
    game.presentation.reset_after_jump(&game.state);
    for _ in 0..4 {
        game.state.tick(&[]);
    }
    game.update_fx(0.0);
    assert!(
        game.presentation.sounds_pending.is_empty(),
        "seek discards queued impacts"
    );
}

#[test]
fn piledriver_impact_survives_a_frame_batch_past_visual_expiry() {
    for (speed, wall_dt) in [(1.0, 0.45), (32.0, 1.0 / 60.0), (64.0, 1.0 / 60.0)] {
        let mut game =
            Game::with_viewport(aftermine_sim::Scenario::skirmish(), Vec2::new(1280., 800.))
                .unwrap();
        let at = game.state.units()[0].pos;
        game.presentation.spawn_fx(
            &game.state,
            &[Event::AttackHit {
                attacker: UnitId(999),
                attacker_kind: UnitKind::Piledriver,
                weapon: 0,
                target: None,
                attacker_pos: at,
                target_pos: at,
            }],
        );
        game.presentation.sounds_pending.clear();
        game.clock.paused = false;
        game.clock.speed = speed;
        game.advance_wall_clock(wall_dt, crate::pacing::LEAST_CATCH_UP, None);
        assert!(
            game.state.current_tick() as f32 * crate::game::TICK_DT
                >= crate::game::ShotStyle::Kinetic { heavy: true }.life(),
            "premise: one batch outlives the report"
        );
        game.update_fx(wall_dt);
        let impacts = |game: &Game| {
            game.presentation
                .sounds_pending
                .iter()
                .filter(|(kind, _)| *kind == SoundKind::PiledriverImpact)
                .count()
        };
        assert_eq!(impacts(&game), 1, "speed={speed}");
        assert!(!game.presentation.fx.iter().any(|fx| matches!(
            fx.kind,
            EffectKind::DirectShot {
                attacker: Some(UnitId(999)),
                ..
            }
        )));
        game.presentation.sounds_pending.clear();
        game.update_fx(wall_dt);
        assert_eq!(impacts(&game), 0, "a pruned report cannot repeat its sound");
    }
}

#[test]
fn a_scout_that_stops_short_with_its_tile_in_sight_gets_no_stall_feedback() {
    let mut game = Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        Vec2::new(1280.0, 800.0),
    )
    .unwrap();
    let human = game.presentation.human;
    let stall = |reason| Event::OrderStalled {
        unit: UnitId(999),
        player: human,
        pos: chassis::grid::TilePos::new(10, 10).center(),
        reason,
    };
    let pinged = |game: &Game| {
        game.presentation
            .fx
            .iter()
            .any(|fx| matches!(fx.kind, EffectKind::Ping { .. }))
    };
    game.presentation.spawn_fx(
        &game.state,
        &[stall(aftermine_sim::StallReason::SafeVantage)],
    );
    assert!(game.presentation.toasts.is_empty());
    assert!(!pinged(&game));
    // A scout that never got its view is still told so.
    game.presentation.spawn_fx(
        &game.state,
        &[stall(aftermine_sim::StallReason::NoSafeVantage)],
    );
    assert!(
        game.presentation
            .toasts
            .iter()
            .any(|toast| toast.text == "Surveyor can't see there safely")
    );
    assert!(pinged(&game));
}

/// An `OrderStalled` for the human's seat, `reason`, from a unit that isn't
/// a scout.
fn worker_stall(game: &Game, reason: aftermine_sim::StallReason) -> Event {
    Event::OrderStalled {
        unit: UnitId(999),
        player: game.presentation.human,
        pos: chassis::grid::TilePos::new(10, 10).center(),
        reason,
    }
}

fn pings(game: &Game) -> usize {
    game.presentation
        .fx
        .iter()
        .filter(|fx| matches!(fx.kind, EffectKind::Ping { .. }))
        .count()
}

#[test]
fn a_crowd_stalled_on_one_order_reports_once() {
    let mut game = Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        Vec2::new(1280.0, 800.0),
    )
    .unwrap();
    let stall = worker_stall(&game, aftermine_sim::StallReason::NoRoute);
    game.presentation.spawn_fx(
        &game.state,
        &[stall.clone(), stall.clone(), stall.clone(), stall.clone()],
    );
    assert_eq!(game.presentation.toasts.len(), 1);
    assert_eq!(pings(&game), 1, "one ring for the whole crowd");
    game.presentation
        .spawn_fx(&game.state, std::slice::from_ref(&stall));
    assert_eq!(pings(&game), 1, "stragglers stay quiet");

    game.issue(aftermine_sim::Command::Stop { units: Vec::new() });
    game.presentation
        .spawn_fx(&game.state, std::slice::from_ref(&stall));
    assert_eq!(pings(&game), 2, "the next order may stall aloud");
}

#[test]
fn a_stall_reason_speaks_again_after_going_unheard() {
    let mut game = Game::with_viewport(
        aftermine_sim::Scenario::skirmish(),
        Vec2::new(1280.0, 800.0),
    )
    .unwrap();
    let hold = aftermine_sim::StallReason::NoRoute;
    assert!(game.presentation.stall_is_news(hold, 1000));
    assert!(!game.presentation.stall_is_news(hold, 1399));
    assert!(
        !game.presentation.stall_is_news(hold, 1700),
        "each repeat restarts the quiet"
    );
    assert!(game.presentation.stall_is_news(hold, 2100));
}

#[test]
fn a_replay_gives_none_of_its_seats_private_feedback() {
    let feedback = |stance| {
        let mut game = Game::with_viewport(
            aftermine_sim::Scenario::skirmish(),
            Vec2::new(1280.0, 800.0),
        )
        .unwrap();
        game.presentation.stance = stance;
        let player = game.presentation.human;
        let trained = game
            .state
            .units()
            .iter()
            .find(|unit| unit.player == player)
            .expect("the seat starts with a unit")
            .clone();
        look_away(&mut game, world_vec(trained.pos));
        let events = [
            Event::CommandRejected {
                player,
                reason: aftermine_sim::command::RejectReason::NotEnoughScrap,
            },
            Event::BuildingCompleted {
                building: BuildingId(999),
                player,
                kind: BuildingKind::Turret,
                tier: 1,
            },
            Event::BuildingCompleted {
                building: BuildingId(998),
                player,
                kind: BuildingKind::Turret,
                tier: 0,
            },
            Event::UnitTrained {
                building: BuildingId(997),
                unit: trained.id,
                kind: trained.kind,
                player,
            },
            Event::ScrapDeposited {
                unit: UnitId(998),
                foundry: BuildingId(996),
                player,
                amount: 5,
            },
            Event::DamageTaken {
                player,
                pos: trained.pos,
            },
            worker_stall(&game, aftermine_sim::StallReason::NoRoute),
        ];
        game.presentation.spawn_fx(&game.state, &events);
        let toasts: Vec<_> = game
            .presentation
            .toasts
            .iter()
            .map(|toast| toast.text.clone())
            .collect();
        let sounds: Vec<_> = game
            .presentation
            .sounds_pending
            .iter()
            .map(|(sound, _)| *sound)
            .collect();
        (toasts, sounds, game.presentation.alerts.len(), pings(&game))
    };

    let (toasts, sounds, alerts, pings) = feedback(crate::game::Stance::Seat);
    assert_eq!(
        toasts,
        [
            "Not enough scrap",
            "Heavy Turret online",
            "Can't reach that"
        ]
    );
    assert_eq!(
        sounds,
        [
            SoundKind::Denied,
            SoundKind::UpgradeDone,
            SoundKind::TrainDone,
            SoundKind::TrainDone,
            SoundKind::Deposit,
            SoundKind::Alert,
        ]
    );
    assert_eq!(alerts, 1, "the under-attack marker");
    assert_eq!(pings, 2, "the new unit and the stalled order");

    let (toasts, sounds, alerts, pings) = feedback(crate::game::Stance::Spectator);
    assert!(toasts.is_empty(), "{toasts:?}");
    assert!(sounds.is_empty(), "{sounds:?}");
    assert_eq!((alerts, pings), (0, 0));
}

#[test]
fn coincident_impacts_each_sound_their_own_payload() {
    use aftermine_sim::{PlayerId, ProjectileKind};
    let mut scenario = aftermine_sim::Scenario::skirmish();
    for seat in &mut scenario.players {
        seat.bot_config = None;
    }
    for (player, kind, x) in [(0, UnitKind::Bombard, 8), (1, UnitKind::Avalanche, 28)] {
        scenario.units.push(aftermine_sim::scenario::UnitSpec {
            player,
            kind,
            x,
            y: 16,
        });
    }
    let mut game = Game::with_viewport(scenario, Vec2::new(1280.0, 800.0)).unwrap();
    let at = chassis::grid::TilePos::new(5, 5).center();
    let shells: Vec<_> = [
        (PlayerId(0), UnitKind::Bombard, ProjectileKind::Shell),
        (PlayerId(1), UnitKind::Avalanche, ProjectileKind::Missile),
    ]
    .into_iter()
    .map(|(player, shooter, kind)| {
        let shooter = game
            .state
            .units()
            .iter()
            .find(|unit| unit.player == player && unit.kind == shooter)
            .unwrap();
        aftermine_sim::state::Shell {
            kind,
            player,
            shooter: Target::Unit(shooter.id),
            launch: shooter.pos,
            impact: at,
            launched_at: 0,
            arrival: 0,
            damage: 1,
            targets: aftermine_sim::stats::DomainMask::GROUND,
            splash: None,
        }
    })
    .collect();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    wire["shells"] = serde_json::json!(shells);
    game.replace_state_after_jump(&serde_json::from_value(wire).unwrap());
    game.present_ticks(1);
    assert!(game.my_vision().visible(chassis::grid::TilePos::new(5, 5)));
    let heard: Vec<_> = game
        .presentation
        .sounds_pending
        .iter()
        .filter(|(_, pos)| *pos == Some(world_vec(at)))
        .map(|(kind, _)| *kind)
        .collect();
    assert_eq!(heard, [SoundKind::Artillery, SoundKind::RocketImpact]);
}

#[test]
fn fire_on_a_seat_s_own_structures_cues_the_score_only_when_it_lasts() {
    let mut game = Game::new(aftermine_sim::Scenario::skirmish()).unwrap();
    let human = game.presentation.human;
    let building = game
        .state
        .buildings()
        .iter()
        .find(|building| building.player == human)
        .expect("a structure of the seat's own");
    let (id, at, center) = (building.id, building.anchor.center(), building.center());
    let hit = |gun: u32| {
        [
            Event::AttackHit {
                attacker: UnitId(1000 + gun),
                attacker_kind: UnitKind::Sentinel,
                weapon: 0,
                target: Some(Target::Building(id)),
                attacker_pos: at,
                target_pos: at,
            },
            Event::DamageTaken {
                player: human,
                pos: center,
            },
        ]
    };
    game.presentation.spawn_fx(&game.state, &hit(0));
    let stray = game.presentation.score_cues();
    assert!(!stray.siege, "one stray shot is no siege");
    assert_eq!(stray.guns, 1, "but its gun is heard");
    for gun in 1..=20 {
        game.presentation.update_fx(&game.state, 0.2);
        game.presentation.spawn_fx(&game.state, &hit(gun));
    }
    let cues = game.presentation.score_cues();
    assert!(cues.siege, "sustained fire on the base is a siege");
    assert!(
        cues.big_battle,
        "twenty guns heard at once are a big battle"
    );
    assert!(!cues.final_push);

    game.presentation.reset_after_jump(&game.state);
    assert_eq!(
        game.presentation.score_cues(),
        crate::soundtrack::Cues::default(),
        "a jump leaves the fight it heard behind"
    );
}

#[test]
fn shelling_a_seat_s_structures_lays_siege_but_hits_on_its_units_do_not() {
    let mut game = Game::new(aftermine_sim::Scenario::skirmish()).unwrap();
    let human = game.presentation.human;
    let structure = game
        .state
        .buildings()
        .iter()
        .find(|building| building.player == human)
        .expect("a structure of the seat's own")
        .center();
    let unit = game
        .state
        .units()
        .iter()
        .find(|unit| unit.player == human)
        .expect("a unit of the seat's own")
        .pos;
    let damage = |pos| [Event::DamageTaken { player: human, pos }];
    for _ in 0..20 {
        game.presentation.update_fx(&game.state, 0.2);
        game.presentation.spawn_fx(&game.state, &damage(unit));
    }
    assert!(
        !game.presentation.score_cues().siege,
        "hits on its units are no siege"
    );
    for _ in 0..20 {
        game.presentation.update_fx(&game.state, 0.2);
        game.presentation.spawn_fx(&game.state, &damage(structure));
    }
    let cues = game.presentation.score_cues();
    assert!(
        cues.siege,
        "shells and splash from guns it cannot see still lay siege"
    );
    assert_eq!(cues.guns, 0, "but say nothing of those guns");
}

#[test]
fn hitting_hostile_structures_early_is_no_final_push() {
    let mut game = Game::new(aftermine_sim::Scenario::skirmish()).unwrap();
    let human = game.presentation.human;
    let gun = game
        .state
        .units()
        .iter()
        .find(|unit| unit.player == human)
        .expect("a unit of the seat's own")
        .id;
    let building = game
        .state
        .buildings()
        .iter()
        .find(|building| game.state.hostile(human, building.player))
        .expect("a hostile structure");
    let (id, at) = (building.id, building.anchor.center());
    for _ in 0..20 {
        game.presentation.update_fx(&game.state, 0.2);
        game.presentation.spawn_fx(
            &game.state,
            &[Event::AttackHit {
                attacker: gun,
                attacker_kind: UnitKind::Sentinel,
                weapon: 0,
                target: Some(Target::Building(id)),
                attacker_pos: at,
                target_pos: at,
            }],
        );
    }
    assert!(game.state.current_tick() < crate::soundtrack::FINAL_PUSH_AFTER);
    assert!(!game.presentation.score_cues().final_push);
}

#[test]
fn an_artillery_assault_late_in_a_match_is_a_final_push() {
    let mut game = Game::new(aftermine_sim::Scenario::skirmish()).unwrap();
    let mut wire = serde_json::to_value(&*game.state).unwrap();
    wire["tick"] = serde_json::json!(crate::soundtrack::FINAL_PUSH_AFTER);
    let state: aftermine_sim::State = serde_json::from_value(wire).unwrap();
    game.replace_state_after_jump(&state);
    game.presentation.overlay = true;
    let human = game.presentation.human;
    let gun = game
        .state
        .units()
        .iter()
        .find(|unit| unit.player == human)
        .expect("a unit of the seat's own")
        .id;
    let building = game
        .state
        .buildings()
        .iter()
        .find(|building| game.state.hostile(human, building.player))
        .expect("a hostile structure");
    let (id, at) = (building.id, building.anchor.center());
    for _ in 0..20 {
        game.presentation.update_fx(&game.state, 0.2);
        game.presentation.spawn_fx(
            &game.state,
            &[Event::ShellLaunched {
                shooter: Target::Unit(gun),
                unit_pose: None,
                target: Some(Target::Building(id)),
                player: human,
                from: at,
                to: at,
                flight: 20,
            }],
        );
    }
    assert!(game.presentation.score_cues().final_push);
}

#[test]
fn a_seat_s_news_is_heard_from_where_it_happened() {
    let mut game = Game::new(aftermine_sim::Scenario::skirmish()).unwrap();
    let human = game.presentation.human;
    let foundry = game
        .state
        .buildings()
        .iter()
        .find(|building| building.player == human && building.kind == BuildingKind::Foundry)
        .expect("the seat's Foundry");
    let (building, center) = (foundry.id, world_vec(foundry.center()));
    let unit = game
        .state
        .units()
        .iter()
        .find(|unit| unit.player == human)
        .expect("the seat starts with a unit");
    let (id, kind, pos) = (unit.id, unit.kind, unit.pos);
    game.presentation.spawn_fx(
        &game.state,
        &[
            Event::BuildingCompleted {
                building,
                player: human,
                kind: BuildingKind::Foundry,
                tier: 0,
            },
            Event::BuildingCompleted {
                building,
                player: human,
                kind: BuildingKind::Foundry,
                tier: 1,
            },
            Event::UnitTrained {
                building,
                unit: id,
                kind,
                player: human,
            },
            Event::UnitAssembled {
                cradle: BuildingId(999),
                unit: id,
                kind,
                player: human,
                pos,
            },
        ],
    );
    assert_eq!(
        game.presentation.sounds_pending,
        [
            (SoundKind::TrainDone, Some(center)),
            (SoundKind::UpgradeDone, Some(center)),
            (SoundKind::TrainDone, Some(world_vec(pos))),
            (SoundKind::TrainDone, Some(world_vec(pos))),
        ]
    );
}

#[test]
fn a_drop_off_is_heard_from_the_foundry_that_took_it() {
    let mut game = Game::new(aftermine_sim::Scenario::skirmish()).unwrap();
    let human = game.presentation.human;
    let foundry = game
        .state
        .buildings()
        .iter()
        .find(|building| building.player == human && building.kind == BuildingKind::Foundry)
        .expect("the seat's Foundry");
    let (id, center) = (foundry.id, world_vec(foundry.center()));
    game.presentation.spawn_fx(
        &game.state,
        &[Event::ScrapDeposited {
            unit: UnitId(999),
            foundry: id,
            player: human,
            amount: 5,
        }],
    );
    assert_eq!(
        game.presentation.sounds_pending,
        [(SoundKind::Deposit, Some(center))],
        "positioned, so the camera's distance applies to it"
    );
}

#[test]
fn a_hostile_experimental_says_when_it_starts_and_when_it_stands_up() {
    let mut game = Game::new(aftermine_sim::Scenario::skirmish()).unwrap();
    game.presentation
        .raise_cradle_alert(Vec2::new(10.0, 10.0), UnitKind::Roc);
    game.presentation
        .raise_assembled_alert(Vec2::new(11.5, 11.5), UnitKind::Roc);
    let toasts: Vec<_> = game
        .presentation
        .toasts
        .iter()
        .map(|toast| toast.text.as_str())
        .collect();
    assert_eq!(toasts, ["Enemy Roc assembling", "Enemy Roc assembled"]);
    assert!(
        game.presentation
            .alerts
            .iter()
            .all(|&(_, _, kind)| kind == AlertKind::Assembly(UnitKind::Roc)),
        "both mark the minimap"
    );
    assert_eq!(game.presentation.last_alert, Some(Vec2::new(11.5, 11.5)));
}
