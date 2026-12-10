use super::*;
use chassis::fx::Fx;

#[test]
fn parked_bodies_mark_exactly_the_resting_friendly_ground_tiles() {
    let mut state = crate::Scenario::skirmish()
        .build()
        .expect("skirmish builds");
    for _ in 0..90 {
        state.tick(&[]);
    }
    let (width, height) = (state.map.width(), state.map.height());
    state.units[0].pos = TilePos::new(-1, 2).center();
    state.units[0].path = None;
    state.units[0].set_drive_speed(Fx::ZERO);
    let mut marked = 0;
    for player in 0..state.players.len() {
        let viewer = PlayerId::from_index(player);
        let parked = state.parked_bodies(viewer);
        for y in -1..=height {
            for x in -1..=width {
                let tile = TilePos::new(x, y);
                let resting = state.map.grid().get(tile).is_some()
                    && state.units.iter().any(|u| {
                        u.hp > 0
                            && u.domain() == crate::stats::Domain::Ground
                            && u.drive_speed() == Fx::ZERO
                            && u.path.is_none()
                            && !state.hostile(viewer, u.player)
                            && u.tile() == tile
                    });
                assert_eq!(parked.blocks(tile), resting, "{viewer:?} {tile:?}");
                marked += usize::from(resting);
            }
        }
    }
    assert!(marked > 0, "no body was resting");
}

fn tiny_state() -> State {
    let (map, _) = Map::parse(&["....", "....", "....", "...."]).unwrap();
    State::assemble(
        map,
        vec![Player {
            name: "p".into(),
            team: 0,
            scrap: 0,
            recovery: Recovery::Ready,
            resigned: false,
            eliminated_at: None,
        }],
    )
}

#[test]
fn unit_lookup_by_id_uses_sorted_order() {
    let mut state = tiny_state();
    let a = state.spawn_unit(
        PlayerId(0),
        UnitKind::Harvester,
        TilePos::new(0, 0).center(),
    );
    let b = state.spawn_unit(PlayerId(0), UnitKind::Sentinel, TilePos::new(1, 1).center());
    assert_eq!(state.unit(a).unwrap().kind, UnitKind::Harvester);
    assert_eq!(state.unit(b).unwrap().kind, UnitKind::Sentinel);
    assert_eq!(state.unit(UnitId(99)), None);
}

#[test]
fn mirrored_spawns_face_mirrored_headings() {
    let mut state = tiny_state();
    let (width, height) = (state.map().width(), state.map().height());
    for kind in UnitKind::ALL {
        for (x, y) in [(0, 0), (0, 1), (1, 3), (2, 0)] {
            let tile = TilePos::new(x, y);
            let turned = TilePos::new(width - 1 - x, height - 1 - y);
            let a = state.spawn_unit(PlayerId(0), kind, tile.center());
            let b = state.spawn_unit(PlayerId(0), kind, turned.center());
            let heading = |id| state.unit(id).unwrap().heading;
            assert_eq!(
                heading(b),
                heading(a).wrapping_add(128),
                "{kind:?} at {tile:?}"
            );
        }
    }
}

#[test]
fn building_blocks_passability() {
    let mut state = tiny_state();
    state.place_building(PlayerId(0), BuildingKind::Foundry, TilePos::new(1, 1));
    assert!(state.passable(TilePos::new(0, 0)));
    for pos in [(1, 1), (2, 1), (1, 2), (2, 2)] {
        assert!(!state.passable(TilePos::new(pos.0, pos.1)));
    }
    assert!(state.passable(TilePos::new(3, 3)));
}

#[test]
fn a_provisional_site_over_a_hidden_building_leaves_its_ground_blocked() {
    let mut state = tiny_state();
    state.place_building(PlayerId(0), BuildingKind::Foundry, TilePos::new(1, 1));
    let before = state.building_occupancy.clone();
    state.place_provisional_site(PlayerId(0), BuildingKind::Turret, TilePos::new(1, 1));
    assert_eq!(state.building_occupancy, before);
    state.rebuild_building_occupancy();
    assert_eq!(state.building_occupancy, before);
}

#[test]
fn building_geometry() {
    let mut state = tiny_state();
    let id = state.place_building(PlayerId(0), BuildingKind::Foundry, TilePos::new(1, 1));
    let b = state.building(id).unwrap();
    assert_eq!(b.center(), Vec2Fx::new(Fx::from_num(2), Fx::from_num(2)));
    // A point due west clamps to the footprint's west face.
    let probe = Vec2Fx::new(Fx::ZERO, Fx::from_num(2));
    assert_eq!(
        b.closest_point_to(probe),
        Vec2Fx::new(Fx::from_num(1), Fx::from_num(2))
    );
    assert_eq!(b.tiles().count(), 4);
}

#[test]
fn a_site_or_upgrade_passes_its_stages_at_equal_shares_of_its_rung_labor() {
    let mut state = tiny_state();
    let id = state.place_building(PlayerId(0), BuildingKind::Turret, TilePos::new(1, 1));
    let mut building = state.building(id).unwrap().clone();
    assert_eq!(building.construction_stage(), None, "a built rung has none");
    building.phase = BuildingPhase::Provisional;
    assert_eq!(building.construction_stage(), Some(0));
    let site: fn(u32) -> BuildingPhase = |progress| BuildingPhase::Site { progress };
    let upgrade: fn(u32) -> BuildingPhase = |progress| BuildingPhase::Upgrading {
        progress,
        prior_hp: 1,
    };
    for (tier, phase) in [(0, site), (1, upgrade)] {
        building.tier = tier;
        let total = building.stats().construction.build_ticks;
        let stages = u32::from(crate::stats::CONSTRUCTION_STAGES);
        let stage = |building: &mut Building, progress| {
            building.phase = phase(progress);
            building.construction_stage().unwrap()
        };
        assert_eq!(stage(&mut building, 0), 0);
        for next in 1..stages {
            let first = (next * total).div_ceil(stages);
            assert_eq!(
                stage(&mut building, first - 1),
                u8::try_from(next - 1).unwrap()
            );
            assert_eq!(stage(&mut building, first), u8::try_from(next).unwrap());
        }
        assert_eq!(stage(&mut building, total), 2, "the last stage holds");
    }
}

#[test]
fn the_progress_ceiling_keeps_the_construction_ramp_in_u32() {
    // Unit welds ramp over the full max_hp — same product, same
    // ceiling, same obligation for every machine on the roster.
    const UNIT_KINDS: [UnitKind; 8] = [
        UnitKind::Harvester,
        UnitKind::Sentinel,
        UnitKind::Scuttler,
        UnitKind::Lancer,
        UnitKind::Bombard,
        UnitKind::Flakhound,
        UnitKind::Buzzard,
        UnitKind::Talon,
    ];
    // Construction, repair, and salvage all price one tick of work as
    // `ramp * (meter + 1) / ramp_ticks` in u32. The ceiling is only
    // worth anything if that product still fits at the ceiling.
    const KINDS: [BuildingKind; 7] = [
        BuildingKind::Foundry,
        BuildingKind::Turret,
        BuildingKind::Fabricator,
        BuildingKind::FlakTurret,
        BuildingKind::Bastion,
        BuildingKind::Array,
        BuildingKind::Reclaimer,
    ];
    for kind in KINDS {
        let stats = kind.base_stats();
        let ramp = u64::from(stats.max_hp - crate::stats::site_start_hp(stats.max_hp));
        assert!(
            u32::try_from(ramp * (u64::from(PROGRESS_ENVELOPE) + 1)).is_ok(),
            "{}: the ramp math must stay inside u32 at the ceiling",
            kind.name()
        );
    }
    for kind in UNIT_KINDS {
        let ramp = u64::from(kind.stats().max_hp);
        assert!(
            u32::try_from(ramp * (u64::from(PROGRESS_ENVELOPE) + 1)).is_ok(),
            "{}: the unit weld ramp must stay inside u32 at the ceiling",
            kind.name()
        );
    }
}

#[test]
fn the_coordinate_envelope_admits_every_legal_map_and_refuses_the_extremes() {
    assert!(tile_inside_envelope(TilePos::new(
        i32::from(MAX_MAP_EDGE),
        i32::from(MAX_MAP_EDGE)
    )));
    assert!(tile_inside_envelope(TilePos::new(-1, -1)));
    assert!(!tile_inside_envelope(TilePos::new(i32::MAX, 0)));
    assert!(!tile_inside_envelope(TilePos::new(0, i32::MIN)));
    assert!(point_inside_envelope(
        TilePos::new(i32::from(MAX_MAP_EDGE), 0).center()
    ));
    assert!(!point_inside_envelope(Vec2Fx::new(
        Fx::from_bits(i64::MAX),
        Fx::ZERO
    )));
}

#[test]
fn state_hash_changes_with_content() {
    let mut a = tiny_state();
    let b = tiny_state();
    assert_eq!(a.hash(), b.hash());
    a.spawn_unit(PlayerId(0), UnitKind::Harvester, Vec2Fx::ZERO);
    assert_ne!(a.hash(), b.hash());
}

fn flying(launch: Vec2Fx, impact: Vec2Fx, launched_at: Tick, arrival: Tick) -> Shell {
    Shell {
        kind: ProjectileKind::Shell,
        shooter: Target::Unit(UnitId(0)),
        player: PlayerId(0),
        launch,
        impact,
        launched_at,
        arrival,
        damage: 1,
        targets: crate::stats::DomainMask::GROUND,
        splash: None,
    }
}

#[test]
fn a_shell_flies_its_straight_track_and_rests_at_impact() {
    let launch = Vec2Fx::new(Fx::lit("2"), Fx::lit("4"));
    let impact = Vec2Fx::new(Fx::lit("10"), Fx::lit("8"));
    let shell = flying(launch, impact, 10, 14);
    assert_eq!(shell.flight_position(10), launch);
    assert_eq!(
        shell.flight_position(12),
        Vec2Fx::new(Fx::lit("6"), Fx::lit("6"))
    );
    assert_eq!(shell.flight_position(14), impact);
    assert_eq!(shell.flight_position(99), impact);
}

#[test]
fn forged_flight_ticks_saturate_instead_of_overflowing() {
    let launch = Vec2Fx::new(Fx::lit("2"), Fx::lit("4"));
    let impact = Vec2Fx::new(Fx::lit("10"), Fx::lit("8"));
    assert_eq!(flying(launch, impact, 50, 60).flight_position(3), launch);
    assert_eq!(flying(launch, impact, 7, 7).flight_position(3), impact);
    let endless = flying(launch, impact, 0, Tick::MAX).flight_position(Tick::MAX - 1);
    assert!(endless.dist_sq(impact) < Fx::lit("0.0001"));
}

#[test]
fn mirrored_shells_fly_exactly_mirrored_tracks() {
    let center = Vec2Fx::new(Fx::lit("32"), Fx::lit("24"));
    let mirror = |p: Vec2Fx| center + center - p;
    let launch = Vec2Fx::new(Fx::lit("3.3"), Fx::lit("7.1"));
    let impact = Vec2Fx::new(Fx::lit("17.9"), Fx::lit("2.6"));
    let shell = flying(launch, impact, 0, 7);
    let twin = flying(mirror(launch), mirror(impact), 0, 7);
    for now in 0..=7 {
        assert_eq!(
            mirror(shell.flight_position(now)),
            twin.flight_position(now),
            "{now}"
        );
    }
}

#[test]
fn a_rider_keeps_its_damage_stamp_through_the_ride() {
    let mut walker = Unit::at_rest(
        UnitId(7),
        PlayerId(0),
        UnitKind::Sentinel,
        Vec2Fx::new(Fx::from_num(3), Fx::from_num(3)),
        0,
    );
    walker.damaged_at = Some(41);
    let rider = Rider::board(&walker);
    assert_eq!(rider.damaged_at, Some(41));
    let landed = rider.disembark(PlayerId(0), walker.pos);
    assert_eq!(landed.damaged_at, Some(41), "a ride is no rest");
}

/// The full per-query scan [`ChargeLens`] replaced, kept as the reference.
fn scanned_charge_detection(state: &State, viewer: PlayerId, anchor: TilePos) -> bool {
    let scout_r = crate::stats::RULES.charge_scout_detect_radius;
    let scouted = state.units.iter().any(|u| {
        u.hp > 0
            && !state.hostile(viewer, u.player)
            && u.kind.stats().charge_detection
            && u.tile().chebyshev(anchor) <= scout_r
    });
    if scouted {
        return true;
    }
    let deep_r = crate::stats::RULES.charge_array_detect_radius;
    let base_r = crate::stats::RULES.charge_base_array_detect_radius;
    state.buildings.iter().any(|b| {
        b.hp > 0
            && b.built()
            && b.kind == BuildingKind::Array
            && !state.hostile(viewer, b.player)
            && {
                let r = if b.tier >= 1 { deep_r } else { base_r };
                let (dx, dy) = (anchor.x - b.anchor.x, anchor.y - b.anchor.y);
                dx * dx + dy * dy <= r * r
            }
    })
}

fn scanned_apparent(state: &State, viewer: PlayerId, building: &Building) -> bool {
    if building.provisional() {
        return !state.hostile(viewer, building.player);
    }
    if !building.kind.is_stealthy() || !building.built() || !state.hostile(viewer, building.player)
    {
        return true;
    }
    scanned_charge_detection(state, viewer, building.anchor)
}

/// Four seats on three teams over a 64-tile floor: live, dead and
/// non-detecting machines, and Arrays at base tier, deep tier, mid-upgrade,
/// under construction and destroyed, with every seat's charges, sites and
/// provisional blueprints scattered between them.
fn charge_detection_field() -> State {
    let rows = vec![".".repeat(64); 64];
    let (map, _) = Map::parse(&rows).unwrap();
    let seat = |team| Player {
        name: "p".into(),
        team,
        scrap: 0,
        recovery: Recovery::Ready,
        resigned: false,
        eliminated_at: None,
    };
    let mut state = State::assemble(map, vec![seat(0), seat(1), seat(0), seat(2)]);
    let at = |x, y| TilePos::new(x, y).center();
    state.spawn_unit(PlayerId(0), UnitKind::Kestrel, at(9, 11));
    state.spawn_unit(PlayerId(2), UnitKind::Surveyor, at(41, 13));
    state.spawn_unit(PlayerId(1), UnitKind::Kestrel, at(30, 31));
    state.spawn_unit(PlayerId(1), UnitKind::Surveyor, at(62, 1));
    let dead = state.spawn_unit(PlayerId(3), UnitKind::Surveyor, at(50, 50));
    state.unit_mut(dead).unwrap().hp = 0;
    state.spawn_unit(PlayerId(3), UnitKind::Sentinel, at(20, 40));
    state.place_building(PlayerId(1), BuildingKind::Array, TilePos::new(5, 40));
    let deep = state.place_building(PlayerId(0), BuildingKind::Array, TilePos::new(40, 41));
    let deep_far = state.place_building(PlayerId(3), BuildingKind::Array, TilePos::new(51, 24));
    let upgrading = state.place_building(PlayerId(3), BuildingKind::Array, TilePos::new(25, 5));
    let ruin = state.place_building(PlayerId(2), BuildingKind::Array, TilePos::new(12, 55));
    state.place_site(PlayerId(3), BuildingKind::Array, TilePos::new(56, 6));
    for id in [deep, deep_far, upgrading] {
        state.building_mut(id).unwrap().tier = 1;
    }
    state.building_mut(upgrading).unwrap().phase = BuildingPhase::Upgrading {
        progress: 3,
        prior_hp: 1,
    };
    state.building_mut(ruin).unwrap().hp = 0;
    for (n, y) in (2..64).step_by(5).enumerate() {
        for (m, x) in (3..64).step_by(7).enumerate() {
            let owner = PlayerId::from_index((n + m) % 4);
            let anchor = TilePos::new(x, y);
            match (n * 3 + m) % 5 {
                0 => state.place_site(owner, BuildingKind::ScuttleCharge, anchor),
                1 => state.place_provisional_site(owner, BuildingKind::ScuttleCharge, anchor),
                _ => state.place_building(owner, BuildingKind::ScuttleCharge, anchor),
            };
        }
    }
    state
}

#[test]
fn a_charge_lens_agrees_with_the_full_detection_scan() {
    let state = charge_detection_field();
    let mut detected = [0usize; 2];
    for seat in 0..state.players.len() {
        let viewer = PlayerId::from_index(seat);
        let lens = ChargeLens::new(&state, viewer);
        for y in -3..67 {
            for x in -3..67 {
                let anchor = TilePos::new(x, y);
                let expected = scanned_charge_detection(&state, viewer, anchor);
                assert_eq!(lens.detected_at(anchor), expected, "{viewer:?} {anchor:?}");
                assert_eq!(
                    state.charge_detected_at(viewer, anchor),
                    expected,
                    "{viewer:?} {anchor:?}"
                );
                detected[usize::from(expected)] += 1;
            }
        }
        for building in &state.buildings {
            let expected = scanned_apparent(&state, viewer, building);
            assert_eq!(
                lens.building_apparent(building),
                expected,
                "{viewer:?} {building:?}"
            );
            assert_eq!(
                state.building_apparent(viewer, building),
                expected,
                "{viewer:?} {building:?}"
            );
        }
    }
    assert!(detected[0] > 0 && detected[1] > 0, "{detected:?}");
}
