use super::*;
use aftermine_sim::scenario::ScenarioMode;

#[test]
fn capture_respects_filters_and_overlays_entities() {
    let state = aftermine_sim::Scenario::skirmish().build().unwrap();
    let full = StateView::capture(
        &state,
        StateFilter {
            map: true,
            ..StateFilter::default()
        },
    );
    assert_eq!(full.players.len(), 2);
    assert_eq!(full.units.len(), 8);
    assert_eq!(full.buildings.len(), 2);
    let map = full.map.as_ref().unwrap();
    let flat: String = map.concat();
    assert!(
        flat.contains('A') && flat.contains('B'),
        "both foundries drawn"
    );
    assert!(
        flat.contains('a') && flat.contains('b'),
        "both armies drawn"
    );

    let slim = StateView::capture(&state, StateFilter::default());
    assert!(slim.map.is_none());
    assert!(!slim.hash.is_empty() && slim.hash.starts_with("0x"));
    assert_eq!(slim.hash, full.hash, "views never perturb state");

    let identity_only = StateView::capture(
        &state,
        StateFilter {
            players: false,
            units: false,
            buildings: false,
            map: false,
        },
    );
    assert!(identity_only.players.is_empty());
    assert!(identity_only.units.is_empty());
    assert!(identity_only.buildings.is_empty());
    assert!(identity_only.map.is_none());
    assert_eq!(identity_only.tick, full.tick);
    assert_eq!(identity_only.hash, full.hash);
}

#[test]
fn the_fog_view_reports_only_what_the_seat_has_seen() {
    let state = aftermine_sim::Scenario::skirmish().build().unwrap();
    let fog = FogView::capture(&state, PlayerId(0));
    let omniscient = StateView::capture(&state, StateFilter::default());

    // At tick zero the enemy base is dark: the fog view carries
    // strictly less than the omniscient one.
    assert!(fog.units.len() < omniscient.units.len());
    assert!(fog.buildings.len() < omniscient.buildings.len());
    assert!(fog.ghosts.is_empty(), "nothing hostile has been seen yet");

    let mask_at = |tile: [i32; 2]| {
        fog.mask[as_index(tile[1])]
            .chars()
            .nth(as_index(tile[0]))
            .expect("tile inside the mask")
    };
    let flat: String = fog.mask.concat();
    assert!(
        flat.contains('*') && flat.contains(' '),
        "the opening view has both sight and darkness"
    );
    for unit in fog.units.iter().filter(|u| u.player != 0) {
        assert_eq!(
            mask_at(unit.tile),
            '*',
            "a reported hostile must sit on visible ground"
        );
    }
    for entry in fog.scrap.iter().chain(&fog.wrecks) {
        assert_ne!(
            mask_at(entry.tile),
            ' ',
            "remembered salvage never leaks from unexplored ground"
        );
    }
}

#[test]
fn the_fog_view_carries_only_the_viewing_seats_economy() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.players[0].scrap = 73;
    scenario.players[1].scrap = 987_654;
    let mut state = scenario.build().unwrap();
    state.tick(&[aftermine_sim::PlayerCommand {
        player: PlayerId(0),
        command: aftermine_sim::Command::Surrender,
    }]);

    let fog = FogView::capture(&state, PlayerId(0));
    assert_eq!(fog.player, 0);
    assert_eq!(fog.own_player.id, 0);
    assert_eq!(fog.own_player.scrap, 73);
    assert!(fog.own_player.resigned);
    assert_eq!(
        fog.own_player.units,
        state
            .units()
            .iter()
            .filter(|unit| unit.player.0 == 0)
            .count()
    );
    assert_eq!(
        fog.own_player.buildings,
        state
            .buildings()
            .iter()
            .filter(|building| building.player.0 == 0)
            .count()
    );

    let encoded = serde_json::to_value(&fog).unwrap();
    assert!(
        encoded.get("players").is_none(),
        "opponent rows stay absent"
    );
    assert_eq!(encoded["own_player"]["scrap"], 73);
    assert_ne!(encoded["own_player"]["scrap"], 987_654);

    let omniscient = StateView::capture(&state, StateFilter::default());
    assert!(omniscient.players[0].resigned);
    assert!(!omniscient.players[1].resigned);
}

#[test]
fn the_fog_view_shows_hostile_bodies_but_never_their_minds() {
    let mut state = aftermine_sim::Scenario::skirmish().build().unwrap();
    // March a seat-1 machine into seat 0's sight so a hostile row
    // exists, with a live order program behind it.
    let intruder = state
        .units()
        .iter()
        .find(|u| u.player.0 == 1)
        .expect("seat 1 has starting units")
        .id;
    let own_tile = state.units()[0].tile();
    state.tick(&[aftermine_sim::PlayerCommand {
        player: aftermine_sim::PlayerId(1),
        command: aftermine_sim::Command::Run {
            units: vec![intruder],
            goal: own_tile,
            queue: false,
        },
    }]);
    for _ in 0..2_000 {
        let fog = FogView::capture(&state, aftermine_sim::PlayerId(0));
        if let Some(row) = fog.units.iter().find(|u| u.player == 1) {
            assert_eq!(row.order, None, "a hostile program is fog's to hide");
            assert!(row.queue.is_empty());
            assert_eq!(row.patrolling, None);
            let own = fog.units.iter().find(|u| u.player == 0).unwrap();
            assert!(own.order.is_some(), "own intent stays first-class");
            // Hostile buildings under sight carry no production
            // intelligence either.
            for b in fog.buildings.iter().filter(|b| b.player == 1) {
                assert_eq!(b.queue, None);
                assert_eq!(b.ticks_remaining, None);
                assert_eq!(b.rally, None);
                assert_eq!(b.focus, None);
                if b.built {
                    assert_eq!(b.progress, 0, "training progress is fog's to hide");
                }
            }
            return;
        }
        state.tick(&[]);
    }
    panic!("the intruder never reached seat 0's sight");
}

#[test]
fn the_fog_view_keeps_a_hostile_landing_while_hiding_its_program() {
    use aftermine_sim::scenario::{PlayerSpec, UnitSpec};
    // An open field: seat 0's unarmed Harvester holds sight on the
    // ground a seat-1 Condor is ordered onto, so nothing shoots the
    // airframe down or draws it back into the air.
    let player = |name: &str| PlayerSpec {
        name: name.into(),
        team: None,
        scrap: 100,
        bot: false,
        bot_config: None,
    };
    let scenario = aftermine_sim::Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "landing-fog".into(),
        map: vec![
            "########################".into(),
            "#1.....................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#..2...................#".into(),
            "#......................#".into(),
            "########################".into(),
        ],
        players: vec![player("West"), player("East")],
        units: vec![
            // Beyond the Condor's acquisition range from its landing
            // tile at (13, 8) and off its approach, inside its own sight.
            UnitSpec {
                player: 0,
                kind: UnitKind::Harvester,
                x: 18,
                y: 6,
            },
            UnitSpec {
                player: 1,
                kind: UnitKind::Condor,
                x: 6,
                y: 12,
            },
        ],
        buildings: Vec::new(),
        meta: None,
    };
    let mut state = scenario.build().unwrap();
    let condor = state
        .units()
        .iter()
        .find(|u| u.kind == UnitKind::Condor)
        .expect("the Condor spawned")
        .id;
    state.tick(&[aftermine_sim::PlayerCommand {
        player: PlayerId(1),
        command: aftermine_sim::Command::Run {
            units: vec![condor],
            goal: TilePos::new(13, 8),
            queue: false,
        },
    }]);
    for _ in 0..1_500 {
        state.tick(&[]);
        if !state.unit(condor).is_some_and(aftermine_sim::Unit::landed) {
            continue;
        }
        let fog = FogView::capture(&state, PlayerId(0));
        let seen = fog
            .units
            .iter()
            .find(|u| u.id == condor.0)
            .expect("the parked Condor sits inside seat 0's sight");
        assert!(seen.landed, "a landing is a physical fact fog never hides");
        assert_eq!(seen.order, None, "the program behind it stays hidden");
        assert!(seen.queue.is_empty());
        assert_eq!(seen.patrolling, None);
        assert_eq!(serde_json::to_value(seen).unwrap()["landed"], true);

        let harvester = fog.units.iter().find(|u| u.player == 0).unwrap();
        assert!(!harvester.landed);
        assert!(
            serde_json::to_value(harvester)
                .unwrap()
                .get("landed")
                .is_none(),
            "a machine that is not parked carries no landed field"
        );

        let omniscient = StateView::capture(&state, StateFilter::default());
        let full = omniscient.units.iter().find(|u| u.id == condor.0).unwrap();
        assert!(full.landed);
        assert!(full.order.is_some(), "omniscient captures keep the program");
        return;
    }
    panic!("the Condor never touched down");
}

#[test]
fn unit_view_exposes_queued_orders() {
    let mut state = aftermine_sim::Scenario::skirmish().build().unwrap();
    let mover = state.units()[0].id;
    state.tick(&[aftermine_sim::PlayerCommand {
        player: aftermine_sim::PlayerId(0),
        command: aftermine_sim::Command::Patrol {
            units: vec![mover],
            waypoints: vec![
                chassis::grid::TilePos::new(10, 10),
                chassis::grid::TilePos::new(14, 6),
                chassis::grid::TilePos::new(8, 12),
            ],
        },
    }]);
    let view = StateView::capture(&state, StateFilter::default());
    let u = view.units.iter().find(|u| u.id == mover.0).unwrap();
    assert_eq!(u.patrolling, Some(true));
    assert_eq!(u.queue.len(), 2, "the remaining circuit legs are visible");
}

#[test]
fn building_view_reports_remaining_train_time() {
    let mut state = aftermine_sim::Scenario::skirmish().build().unwrap();
    let foundry = state.buildings()[0].id;
    state.tick(&[aftermine_sim::PlayerCommand {
        player: aftermine_sim::PlayerId(0),
        command: aftermine_sim::Command::Train {
            building: foundry,
            kind: UnitKind::Harvester,
        },
    }]);
    let view = StateView::capture(&state, StateFilter::default());
    let b = view.buildings.iter().find(|b| b.id == foundry.0).unwrap();
    assert_eq!(b.queue.as_deref(), Some([UnitKind::Harvester].as_slice()));
    let remaining = b.ticks_remaining.unwrap();
    assert!(remaining > 0 && remaining <= UnitKind::Harvester.stats().train_ticks);
}

#[test]
fn building_view_exposes_allied_focus_and_redacts_hostile_focus() {
    let target = aftermine_sim::Target::Unit(aftermine_sim::UnitId(7));
    let building = aftermine_sim::Building {
        id: aftermine_sim::BuildingId(3),
        player: aftermine_sim::PlayerId(0),
        kind: aftermine_sim::BuildingKind::Turret,
        anchor: chassis::grid::TilePos::new(4, 5),
        hp: aftermine_sim::BuildingKind::Turret.base_stats().max_hp,
        queue: std::collections::VecDeque::new(),
        phase: aftermine_sim::BuildingPhase::Built { training: 0 },
        rally: None,
        focus: Some(target.into()),
        tier: 0,
        cooldown: 0,
        salvage_drained: 0,
        salvage_credited: 0,
        magazine: None,
        launcher: None,
        gun_heading: Some(0),
    };

    assert_eq!(building_view(&building).focus, Some(target.into()));
    assert_eq!(building_view_redacted(&building).focus, None);
}

#[test]
fn the_overlaid_debug_map_is_a_picture_not_a_parseable_scenario() {
    let state = aftermine_sim::Scenario::skirmish().build().unwrap();
    let view = StateView::capture(
        &state,
        StateFilter {
            map: true,
            ..StateFilter::default()
        },
    );
    let rows = view.map.expect("map requested");
    let flat: String = rows.concat();
    assert!(
        flat.contains('A') || flat.contains('a'),
        "the overlay paints entities as letters"
    );
    // Those entity letters are not in the terrain legend, so the debug
    // map never round-trips back through the scenario parser — the same
    // reason the render-only wreck glyph stays out of authorable maps.
    match aftermine_sim::map::Map::parse(&rows) {
        Err(aftermine_sim::map::MapError::UnknownChar { c, .. }) => {
            assert!(
                c.is_ascii_alphabetic(),
                "rejected on an entity glyph, got {c:?}"
            );
        }
        other => panic!("expected the overlay to be unparseable terrain, got {other:?}"),
    }
}

/// A skirmish staged for [`the_fog_view_and_the_bot_observation_agree`],
/// one tick in.
fn parity_world() -> aftermine_sim::State {
    // Each seat refits its home Extractor into a Deep Bore at once, and West
    // then starts a Maw cradle, so both public rules are compared as well.
    // East's Lattice assembles a round and its Foundry trains where West's
    // raid can see them, and East's Bombard shells the raid while its
    // Turret fires on it.
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.units.push(aftermine_sim::scenario::UnitSpec {
        player: 1,
        kind: aftermine_sim::UnitKind::Bombard,
        x: 37,
        y: 12,
    });
    for player in &mut scenario.players {
        player.scrap = 1_000;
    }
    scenario.players[0].scrap += aftermine_sim::UnitKind::Maw.stats().cost;
    for (seat, kind, x, y) in [
        (0, aftermine_sim::BuildingKind::Extractor, 8, 4),
        (1, aftermine_sim::BuildingKind::Extractor, 30, 18),
        (0, aftermine_sim::BuildingKind::Crucible, 1, 1),
        (1, aftermine_sim::BuildingKind::Crucible, 37, 21),
        (1, aftermine_sim::BuildingKind::Lattice, 35, 15),
        (1, aftermine_sim::BuildingKind::Turret, 33, 12),
    ] {
        scenario
            .buildings
            .push(aftermine_sim::scenario::BuildingSpec {
                player: seat,
                kind,
                x,
                y,
            });
    }
    let state = scenario.build().unwrap();
    // Seat 0 also remembers East's Extractor as a Deep Bore, so a remembered
    // tier is compared, a wreck on dark ground the map no longer holds, fire
    // from out of sight on its Extractor, a round out of the fog, and one of
    // its shells downed.
    let mut value = serde_json::to_value(&state).unwrap();
    assert_eq!(value["vision"][0]["ghosts"], serde_json::json!([]));
    value["vision"][0]["ghosts"] = serde_json::json!([{
        "kind": "extractor",
        "owner": 1,
        "anchor": {"x": 30, "y": 18},
        "hp": aftermine_sim::BuildingKind::Extractor.tier_stats(1).max_hp,
        "tier": 1,
    }]);
    let wreck = TilePos::new(20, 20);
    assert_eq!(state.map().tile(wreck).unwrap().wreck, 0);
    let cell = as_index(wreck.y * state.map().width() + wreck.x);
    value["vision"][0]["explored"]["cells"][cell] = serde_json::json!(true);
    value["vision"][0]["remembered_wreck"]["cells"][cell] = serde_json::json!(7);
    value["vision"][0]["salvage_incidents"] = serde_json::json!([{
        "tile": {"x": 8, "y": 4},
        "from": 5,
        "expires_at": aftermine_sim::stats::RULES.harvest_incident_memory_ticks,
    }]);
    value["vision"][0]["downed_shells"] = serde_json::json!([{
        "tile": {"x": 9, "y": 6},
        "from": 3,
        "expires_at": aftermine_sim::stats::RULES.downed_shell_memory_ticks,
    }]);
    value["vision"][0]["fog_shots"] = serde_json::json!([{
        "entry": {"x": 10, "y": 4},
        "impact": {"x": 8, "y": 4},
        "from": 0,
        "shooter": {"unit": "lancer"},
        "expires_at": aftermine_sim::stats::RULES.fog_shot_memory_ticks,
    }]);
    let mut state: aftermine_sim::State = serde_json::from_value(value).unwrap();
    // Only West raids, so East meets hostiles at home while West's cradle
    // stays out of its sight.
    let raids: Vec<aftermine_sim::PlayerCommand> = [0u8]
        .into_iter()
        .map(|seat| aftermine_sim::PlayerCommand {
            player: PlayerId(seat),
            command: aftermine_sim::Command::Hunt {
                units: state
                    .units()
                    .iter()
                    .filter(|u| u.player.0 == seat && u.kind.stats().harvest.is_none())
                    .map(|u| u.id)
                    .collect(),
                goal: foundry(&state, 1 - seat),
                queue: false,
            },
        })
        .chain(
            state
                .buildings()
                .iter()
                .filter(|b| b.kind == aftermine_sim::BuildingKind::Extractor)
                .map(|b| aftermine_sim::PlayerCommand {
                    player: b.player,
                    command: aftermine_sim::Command::UpgradeBuilding { building: b.id },
                }),
        )
        .chain(
            state
                .buildings()
                .iter()
                .filter(|b| b.player.0 == 1 && b.kind == aftermine_sim::BuildingKind::Foundry)
                .flat_map(|b| [b.id; 5])
                .map(|building| aftermine_sim::PlayerCommand {
                    player: PlayerId(1),
                    command: aftermine_sim::Command::Train {
                        building,
                        kind: aftermine_sim::UnitKind::Harvester,
                    },
                }),
        )
        .collect();
    state.tick(&raids);
    state
}

/// The anchor of `seat`'s Foundry.
fn foundry(state: &aftermine_sim::State, seat: u8) -> TilePos {
    state
        .buildings()
        .iter()
        .find(|b| b.player.0 == seat && b.kind == aftermine_sim::BuildingKind::Foundry)
        .unwrap()
        .anchor
}

/// West's order for a Maw cradle near its Foundry, once its Deep Bore
/// allows one.
fn cradle_order(state: &aftermine_sim::State) -> Option<aftermine_sim::PlayerCommand> {
    if !state.requirements_met(
        PlayerId(0),
        aftermine_sim::BuildingKind::MawCradle
            .base_stats()
            .construction
            .requires,
    ) {
        return None;
    }
    let home = foundry(state, 0);
    let anchor = (0..12)
        .flat_map(|dy| (0..12).map(move |dx| home.offset(dx, dy)))
        .find(|&anchor| {
            state
                .place_refusal(PlayerId(0), aftermine_sim::BuildingKind::MawCradle, anchor)
                .is_none()
        })
        .expect("room for a cradle near West's Foundry");
    let worker = state
        .units()
        .iter()
        .find(|u| u.player.0 == 0 && u.kind.stats().harvest.is_some())
        .unwrap()
        .id;
    Some(aftermine_sim::PlayerCommand {
        player: PlayerId(0),
        command: aftermine_sim::Command::Build {
            units: vec![worker],
            kind: aftermine_sim::BuildingKind::MawCradle,
            anchor,
            queue: false,
            defer: false,
        },
    })
}

/// Bots read `ObservationData` and agents read [`FogView`]; both are
/// fog-honest projections of the same vision and must expose exactly the
/// same world to the same seat. One field differs on purpose and is not
/// compared: a hostile unit row in [`FogView`] reads its exact scrap load,
/// which the screen shows only as one of five fill levels and the bots read
/// as zero.
#[test]
#[expect(clippy::too_many_lines, reason = "one comparison per projected field")]
fn the_fog_view_and_the_bot_observation_agree() {
    use aftermine_sim::observation::ObservationData;
    use std::collections::BTreeSet;

    let mut state = parity_world();
    let mut compared_hostiles = false;
    let mut compared_public = false;
    let mut compared_cradle = false;
    let mut compared_tiered_ghost = false;
    let mut compared_hostile_assembly = false;
    let mut compared_shells = false;
    let mut compared_impacts = false;
    let mut compared_unseen_fire = false;
    let mut compared_downed = false;
    let mut compared_hostile_works = false;
    let mut compared_wreck = false;
    let mut cradle_ordered = false;
    let mut compared_own_site = false;
    let mut compared_fog_shots = false;
    let mut compared_hostile_reload = false;
    let mut compared_turret_reload = false;
    for tick in 0..1_500 {
        if tick % 25 == 0 {
            for seat in [PlayerId(0), PlayerId(1)] {
                let fog = FogView::capture(&state, seat);
                let obs = ObservationData::fog_honest(&state, seat);

                let fog_units: BTreeSet<u32> = fog.units.iter().map(|u| u.id).collect();
                let obs_units: BTreeSet<u32> = obs
                    .my_units
                    .iter()
                    .chain(&obs.ally_units)
                    .chain(&obs.enemy_units)
                    .map(|u| u.id.0)
                    .collect();
                assert_eq!(fog_units, obs_units, "tick {tick} seat {seat:?} units");
                compared_hostiles |= !obs.enemy_units.is_empty();
                let mut fog_rows: Vec<_> = fog
                    .units
                    .iter()
                    .map(|u| (u.id, u.hp, u.landed, u.charges, u.heading, u.reload))
                    .collect();
                fog_rows.sort_unstable();
                let mut obs_rows: Vec<_> = obs
                    .my_units
                    .iter()
                    .chain(&obs.ally_units)
                    .chain(&obs.enemy_units)
                    .map(|u| (u.id.0, u.hp, u.grounded, u.charges, u.heading, u.reload))
                    .collect();
                obs_rows.sort_unstable();
                assert_eq!(fog_rows, obs_rows, "tick {tick} seat {seat:?} unit rows");
                compared_hostile_reload |= obs
                    .enemy_units
                    .iter()
                    .any(|u| u.reload.iter().any(|ticks| *ticks > 0));

                let fog_buildings: BTreeSet<u32> = fog.buildings.iter().map(|b| b.id).collect();
                let obs_buildings: BTreeSet<u32> = obs
                    .my_buildings
                    .iter()
                    .chain(&obs.ally_buildings)
                    .chain(obs.enemy_buildings.iter().filter(|b| b.seen))
                    .map(|b| b.id.0)
                    .collect();
                assert_eq!(
                    fog_buildings, obs_buildings,
                    "tick {tick} seat {seat:?} buildings"
                );
                let mut fog_reloads: Vec<_> =
                    fog.buildings.iter().map(|b| (b.id, b.reload)).collect();
                fog_reloads.sort_unstable();
                let mut obs_reloads: Vec<_> = obs
                    .my_buildings
                    .iter()
                    .chain(&obs.ally_buildings)
                    .chain(obs.enemy_buildings.iter().filter(|b| b.seen))
                    .map(|b| (b.id.0, b.reload))
                    .collect();
                obs_reloads.sort_unstable();
                assert_eq!(
                    fog_reloads, obs_reloads,
                    "tick {tick} seat {seat:?} building reloads"
                );
                compared_turret_reload |= obs
                    .enemy_buildings
                    .iter()
                    .any(|b| b.reload.is_some_and(|ticks| ticks > 0));
                for (index, own) in obs.my_buildings.iter().enumerate() {
                    let seen = fog
                        .buildings
                        .iter()
                        .find(|b| b.id == own.id.0)
                        .expect("the owner's buildings are in both views");
                    if !seen.built {
                        assert_eq!(
                            obs.own_build_progress(index),
                            Some(seen.progress),
                            "tick {tick} seat {seat:?} site progress"
                        );
                        compared_own_site = true;
                    }
                }
                let fog_works: Vec<_> = fog
                    .buildings
                    .iter()
                    .filter_map(|b| Some((aftermine_sim::BuildingId(b.id), b.works?)))
                    .collect();
                assert_eq!(fog_works, obs.works, "tick {tick} seat {seat:?} works");
                compared_hostile_works |= obs
                    .works
                    .iter()
                    .any(|(id, _)| obs.enemy_buildings.iter().any(|b| b.id == *id));

                let key = |owner: u8, kind, x, y, tier| (owner, kind, x, y, tier);
                let fog_ghosts: BTreeSet<_> = fog
                    .ghosts
                    .iter()
                    .map(|g| key(g.owner, g.kind, g.anchor[0], g.anchor[1], g.tier))
                    .collect();
                let obs_known: BTreeSet<_> = obs
                    .enemy_buildings
                    .iter()
                    .map(|b| key(b.player.0, b.kind, b.anchor.x, b.anchor.y, b.tier))
                    .collect();
                let obs_ghosts: BTreeSet<_> = obs
                    .enemy_buildings
                    .iter()
                    .filter(|b| !b.seen)
                    .map(|b| key(b.player.0, b.kind, b.anchor.x, b.anchor.y, b.tier))
                    .collect();
                compared_tiered_ghost |= obs.enemy_buildings.iter().any(|b| !b.seen && b.tier > 0);
                assert!(
                    fog_ghosts.is_subset(&obs_known),
                    "tick {tick} seat {seat:?} ghosts"
                );
                assert!(
                    obs_ghosts.is_subset(&fog_ghosts),
                    "tick {tick} seat {seat:?} ghosts"
                );

                let fog_visible: Vec<bool> = fog
                    .mask
                    .iter()
                    .flat_map(|row| row.chars().map(|c| c == '*'))
                    .collect();
                assert_eq!(fog_visible, obs.visible, "tick {tick} seat {seat:?} sight");
                let fog_explored: Vec<bool> = fog
                    .mask
                    .iter()
                    .flat_map(|row| row.chars().map(|c| c != ' '))
                    .collect();
                assert_eq!(
                    fog_explored, obs.explored,
                    "tick {tick} seat {seat:?} explored"
                );
                let remembered = |tiles: &[RememberedTileView]| -> Vec<_> {
                    tiles
                        .iter()
                        .map(|t| (TilePos::new(t.tile[0], t.tile[1]), t.amount))
                        .collect()
                };
                assert_eq!(
                    remembered(&fog.scrap),
                    obs.known_scrap,
                    "tick {tick} seat {seat:?} scrap"
                );
                assert_eq!(
                    remembered(&fog.wrecks),
                    obs.known_wrecks,
                    "tick {tick} seat {seat:?} wrecks"
                );
                compared_wreck |= obs
                    .known_wrecks
                    .iter()
                    .any(|&(tile, _)| !state.vision(seat).visible(tile));
                assert_eq!(
                    fog.contacts, obs.blips,
                    "tick {tick} seat {seat:?} contacts"
                );

                let fog_public: Vec<_> = fog
                    .public_buildings
                    .iter()
                    .map(|p| {
                        (
                            p.owner,
                            p.kind,
                            p.tier,
                            p.anchor[0],
                            p.anchor[1],
                            p.progress,
                        )
                    })
                    .collect();
                let obs_public: Vec<_> = obs
                    .public_buildings
                    .iter()
                    .map(|p| {
                        (
                            p.owner.0, p.kind, p.tier, p.anchor.x, p.anchor.y, p.progress,
                        )
                    })
                    .collect();
                assert_eq!(fog_public, obs_public, "tick {tick} seat {seat:?} public");
                assert_eq!(
                    fog.magazines, obs.magazines,
                    "tick {tick} seat {seat:?} magazines"
                );
                compared_hostile_assembly |= obs
                    .magazines
                    .iter()
                    .any(|magazine| magazine.detail.is_none() && magazine.assembly.is_some());
                let tiles = |at: &[[i32; 2]]| -> Vec<TilePos> {
                    at.iter().map(|&[x, y]| TilePos::new(x, y)).collect()
                };
                assert_eq!(
                    tiles(&fog.incoming_shells),
                    obs.incoming_shells,
                    "tick {tick} seat {seat:?} incoming shells"
                );
                compared_shells |= !obs.incoming_shells.is_empty();
                assert_eq!(
                    fog.shell_impacts, obs.shell_impacts,
                    "tick {tick} seat {seat:?} shell impacts"
                );
                compared_impacts |= !obs.shell_impacts.is_empty();
                assert_eq!(
                    fog.unseen_fire, obs.salvage_incidents,
                    "tick {tick} seat {seat:?} unseen fire"
                );
                compared_unseen_fire |= !obs.salvage_incidents.is_empty();
                assert_eq!(
                    fog.downed_shells, obs.downed_shells,
                    "tick {tick} seat {seat:?} downed shells"
                );
                compared_downed |= !obs.downed_shells.is_empty();
                assert_eq!(
                    fog.fog_shots, obs.fog_shots,
                    "tick {tick} seat {seat:?} rounds out of the fog"
                );
                compared_fog_shots |= !obs.fog_shots.is_empty();
                assert_eq!(
                    fog.warheads, obs.warheads,
                    "tick {tick} seat {seat:?} warheads"
                );
                compared_public |= obs
                    .public_buildings
                    .iter()
                    .any(|p| !state.vision(seat).visible(p.anchor));
                compared_cradle |= obs.public_buildings.iter().any(|p| {
                    p.progress.is_some_and(|progress| progress > 0)
                        && !state.vision(seat).visible(p.anchor)
                });
            }
        }
        let orders: Vec<_> = if cradle_ordered {
            None
        } else {
            cradle_order(&state)
        }
        .into_iter()
        .collect();
        cradle_ordered |= !orders.is_empty();
        state.tick(&orders);
    }
    assert!(
        cradle_ordered,
        "West's Deep Bore came up in time to order a cradle"
    );
    assert!(
        compared_cradle,
        "a started cradle out of East's sight was compared"
    );
    assert!(
        compared_hostiles,
        "the raids met, so hostile filtering was compared"
    );
    assert!(compared_public, "a Deep Bore out of sight was compared");
    assert!(
        compared_tiered_ghost,
        "an upgraded building out of sight was compared"
    );
    assert!(
        compared_hostile_assembly,
        "a hostile round in assembly was compared"
    );
    assert!(compared_shells, "a hostile shell in flight was compared");
    assert!(compared_impacts, "a hostile shell's landing was compared");
    assert!(compared_unseen_fire, "fire from out of sight was compared");
    assert!(compared_downed, "a shell downed out of sight was compared");
    assert!(compared_fog_shots, "a round out of the fog was compared");
    assert!(
        compared_hostile_works,
        "a hostile producer at work was compared"
    );
    assert!(
        compared_wreck,
        "a wreck remembered out of sight was compared"
    );
    assert!(compared_own_site, "an own site's progress was compared");
    assert!(
        compared_hostile_reload,
        "a hostile machine reloading was compared"
    );
    assert!(
        compared_turret_reload,
        "a hostile turret reloading was compared"
    );
}

#[test]
fn a_fog_view_without_public_buildings_omits_the_field() {
    let state = aftermine_sim::Scenario::skirmish().build().unwrap();
    let json = serde_json::to_value(FogView::capture(&state, PlayerId(0))).unwrap();
    assert!(json.get("public_buildings").is_none());
}

/// Seat 0's Kestrel at `watcher` and seat 1's Mantle mid-basin holding one
/// charge, a tick into the match.
fn watched_mantle(watcher: (i32, i32)) -> State {
    use aftermine_sim::scenario::UnitSpec;
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.units = vec![
        UnitSpec {
            player: 0,
            kind: aftermine_sim::UnitKind::Kestrel,
            x: watcher.0,
            y: watcher.1,
        },
        UnitSpec {
            player: 1,
            kind: aftermine_sim::UnitKind::Mantle,
            x: 24,
            y: 12,
        },
    ];
    let state = scenario.build().unwrap();
    let mut doc = serde_json::to_value(&state).unwrap();
    doc["units"][1]["point_defense"] = serde_json::json!({"charges": 1, "recharge": 7});
    let mut state: State = serde_json::from_value(doc).unwrap();
    state.tick(&[]);
    state
}

#[test]
fn the_fog_view_shows_a_seen_point_defenders_charges_and_nothing_unseen() {
    let state = watched_mantle((20, 12));
    for seat in [0, 1] {
        let fog = FogView::capture(&state, PlayerId(seat));
        let mantle = fog.units.iter().find(|u| u.player == 1).unwrap();
        assert_eq!(mantle.charges, Some(1), "lit emitters show to every viewer");
        let kestrel = fog.units.iter().find(|u| u.player == 0).unwrap();
        assert_eq!(kestrel.charges, None);
    }
    let far = watched_mantle((2, 2));
    let fog = FogView::capture(&far, PlayerId(0));
    assert!(fog.units.iter().all(|u| u.player == 0), "unseen, unshown");
}

#[test]
fn both_views_count_docked_drones_and_name_hosts_but_only_the_owner_sees_orders() {
    let mut scenario = aftermine_sim::Scenario::skirmish();
    scenario.map = vec![".".repeat(30); 22];
    scenario.map[2].replace_range(2..3, "1");
    scenario.map[17].replace_range(25..26, "2");
    scenario.buildings.clear();
    let unit = |player, kind, x, y| aftermine_sim::scenario::UnitSpec { player, kind, x, y };
    scenario.units = vec![
        unit(0, aftermine_sim::UnitKind::Roc, 12, 10),
        unit(1, aftermine_sim::UnitKind::Skyhook, 16, 10),
    ];
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    value["units"][0]["bay"]["docked"] = 4.into();
    value["units"][0]["bay"]["ordered"] = 1.into();
    value["players"][0]["scrap"] = 0.into();
    let mut state: aftermine_sim::State = serde_json::from_value(value).unwrap();
    // The Skyhook brings the drones out.
    for _ in 0..3 {
        state.tick(&[]);
    }
    let roc = state.units()[0].id;
    assert!(
        state.units().iter().any(|u| u.host == Some(roc)),
        "premise: drones are out"
    );
    for seat in [aftermine_sim::PlayerId(0), aftermine_sim::PlayerId(1)] {
        let own = seat.0 == 0;
        let fog = FogView::capture(&state, seat);
        let obs = aftermine_sim::observation::ObservationData::fog_honest(&state, seat);
        let observed: Vec<_> = obs
            .my_units
            .iter()
            .chain(&obs.ally_units)
            .chain(&obs.enemy_units)
            .collect();
        for row in &fog.units {
            let seen = observed.iter().find(|u| u.id.0 == row.id).unwrap();
            assert_eq!(
                row.host,
                seen.host.map(|h| h.0),
                "seat {seat:?} unit {}",
                row.id
            );
            assert_eq!(
                row.bay.map(|b| (b.docked, b.ordered, b.autofill)),
                seen.bay.map(|b| (b.docked, b.ordered, b.autofill)),
                "seat {seat:?} unit {}",
                row.id
            );
        }
        let bay = fog
            .units
            .iter()
            .find(|u| u.id == roc.0)
            .unwrap()
            .bay
            .unwrap();
        assert_eq!(bay.ordered.is_some(), own, "seat {seat:?}");
        assert_eq!(bay.autofill.is_some(), own, "seat {seat:?}");
        assert!(
            fog.units.iter().any(|u| u.host == Some(roc.0)),
            "seat {seat:?} sees whose drones they are"
        );
    }
}

#[test]
fn the_fog_view_shows_a_workers_idle_weld_switch_to_its_side_only() {
    use aftermine_sim::scenario::{PlayerSpec, UnitSpec};
    let player = |name: &str, team| PlayerSpec {
        name: name.into(),
        team: Some(team),
        scrap: 100,
        bot: false,
        bot_config: None,
    };
    let unit = |player, kind, x, y| UnitSpec { player, kind, x, y };
    let scenario = aftermine_sim::Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "idle-weld-fog".into(),
        map: vec![
            "########################".into(),
            "#1..................3..#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#...................2..#".into(),
            "#......................#".into(),
            "########################".into(),
        ],
        players: vec![player("West", 0), player("East", 1), player("North", 0)],
        units: vec![
            unit(0, aftermine_sim::UnitKind::Harvester, 10, 4),
            unit(0, aftermine_sim::UnitKind::Sentinel, 9, 5),
            unit(1, aftermine_sim::UnitKind::Harvester, 13, 4),
            unit(2, aftermine_sim::UnitKind::Harvester, 11, 3),
        ],
        buildings: Vec::new(),
        meta: None,
    };
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    value["units"][3]["worker"]["idle_weld_off"] = true.into();
    let state: aftermine_sim::State = serde_json::from_value(value).unwrap();
    let ids: Vec<u32> = state.units().iter().map(|u| u.id.0).collect();
    let fog = FogView::capture(&state, aftermine_sim::PlayerId(0));
    let switch = |id: u32| {
        fog.units
            .iter()
            .find(|u| u.id == id)
            .unwrap_or_else(|| panic!("unit {id} in sight"))
            .idle_weld
    };
    assert_eq!(switch(ids[0]), Some(true), "an own worker");
    assert_eq!(switch(ids[1]), None, "no switch without harvest gear");
    assert_eq!(switch(ids[2]), None, "a hostile's switch is intent");
    assert_eq!(
        switch(ids[3]),
        Some(false),
        "an ally's, as its bay would be"
    );
}
