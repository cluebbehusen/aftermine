use super::*;
use crate::scenario::{PlayerSpec, ScenarioMode, UnitSpec};
use crate::{Scenario, UnitKind};

impl GroundSalvageDanger {
    pub(crate) fn route_search_count(&self) -> usize {
        self.route_searches.get()
    }
}

fn player(name: &str, team: Option<u8>) -> PlayerSpec {
    PlayerSpec {
        name: name.into(),
        team,
        scrap: 0,
        bot: false,
        bot_config: None,
    }
}

fn allied_incident_state() -> State {
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "allied-incidents".into(),
        map: vec![
            "########################".into(),
            "#1.........2........3..#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "#......................#".into(),
            "########################".into(),
        ],
        players: vec![
            player("West", Some(0)),
            player("Center", Some(0)),
            player("East", Some(1)),
        ],
        units: Vec::new(),
        buildings: Vec::new(),
        meta: None,
    }
    .build()
    .unwrap()
}

fn screened_source(extra_hostile: bool) -> (State, TilePos) {
    let source = TilePos::new(10, 5);
    let mut units = vec![
        UnitSpec {
            player: 0,
            kind: UnitKind::Harvester,
            x: 9,
            y: 5,
        },
        UnitSpec {
            player: 0,
            kind: UnitKind::Sentinel,
            x: 8,
            y: 5,
        },
        UnitSpec {
            player: 1,
            kind: UnitKind::Sentinel,
            x: 12,
            y: 5,
        },
    ];
    if extra_hostile {
        units.push(UnitSpec {
            player: 1,
            kind: UnitKind::Sentinel,
            x: 12,
            y: 6,
        });
    }
    let state = Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "screened-salvage".into(),
        map: vec![
            "####################".into(),
            "#1.................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#................2.#".into(),
            "#..................#".into(),
            "####################".into(),
        ],
        players: vec![
            PlayerSpec {
                name: "West".into(),
                team: None,
                scrap: 0,
                bot: false,
                bot_config: None,
            },
            PlayerSpec {
                name: "East".into(),
                team: None,
                scrap: 0,
                bot: false,
                bot_config: None,
            },
        ],
        units,
        buildings: Vec::new(),
        meta: None,
    }
    .build()
    .unwrap();
    (state, source)
}

#[test]
fn equal_local_ground_value_screens_a_work_zone() {
    let (state, source) = screened_source(false);
    let danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    assert!(!danger.contains(source));
}

#[test]
fn outmatched_local_ground_value_withdraws_a_work_zone() {
    let (state, source) = screened_source(true);
    let danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    assert!(danger.contains(source));
}

#[test]
fn cached_danger_queries_match_the_snapshot_predicate() {
    let (state, _) = screened_source(true);
    let danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    for y in -1..=state.map.height() {
        for x in -1..=state.map.width() {
            let tile = TilePos::new(x, y);
            assert_eq!(
                danger.contains(tile),
                danger.compute_contains(tile),
                "{tile}"
            );
            assert_eq!(
                danger.contains(tile),
                danger.compute_contains(tile),
                "cached {tile}"
            );
        }
    }
}

#[test]
fn exhausted_route_cache_preserves_a_goal_only_danger_exception() {
    let (state, _) = screened_source(false);
    let danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    let start = TilePos::new(2, 3);
    let unreachable = TilePos::new(15, 3);
    let exceptional_goal = TilePos::new(10, 3);

    assert!(
        danger
            .find_route(start, unreachable, |tile| tile.x != 10)
            .is_none()
    );
    assert_eq!(
        danger.last_route_reachability(&[exceptional_goal, unreachable], false),
        Some(vec![false, false])
    );
    assert_eq!(
        danger.last_route_reachability(&[exceptional_goal, unreachable], true),
        Some(vec![true, false]),
        "a goal-specific exception is reachable through its explored cardinal neighbor"
    );
    assert!(
        danger
            .find_route(start, exceptional_goal, |tile| {
                tile == exceptional_goal || tile.x != 10
            })
            .is_some(),
        "the cached exception agrees with a real goal-specific A*"
    );
}

#[test]
fn allied_impact_memory_is_shared_bounded_and_cools_down() {
    let mut state = allied_incident_state();
    let source = TilePos::new(10, 4);
    let north = point(12);
    state.record_salvage_incident(PlayerId(1), source, north);

    let west = state.vision(PlayerId(0)).salvage_incidents();
    let center = state.vision(PlayerId(1)).salvage_incidents();
    assert_eq!(west, center, "teammates receive one shared memory");
    assert_eq!(west.len(), 1);
    assert_eq!(west[0].tile, source);
    assert_eq!(
        west[0].from, north,
        "the record keeps where the fire came from"
    );
    assert_eq!(
        west[0].expires_at,
        state.current_tick() + crate::stats::RULES.harvest_incident_memory_ticks + 1
    );
    let danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    assert!(
        danger.contains(source),
        "the incident source stays ineligible"
    );
    assert!(
        danger.route_safe_from(source, source.offset(-1, 0)),
        "a worker inside the ring may step outward"
    );
    assert!(
        danger.route_safe_from(source.offset(-2, 0), source.offset(-3, 0)),
        "an outward route may keep leaving the ring"
    );
    assert!(
        !danger.route_safe_from(source.offset(-2, 0), source.offset(-1, 0)),
        "an escape cannot turn back toward the impact"
    );
    assert!(
        !danger.route_safe_from(source.offset(-5, 0), source.offset(-4, 0)),
        "a route originating outside cannot enter the incident ring"
    );
    assert!(
        state.vision(PlayerId(2)).salvage_incidents().is_empty(),
        "the hostile team learns nothing from its victim's memory"
    );

    state.tick = west[0].expires_at;
    assert!(
        !GroundSalvageDanger::capture(&state, PlayerId(0)).contains(source),
        "the incident stops affecting routes exactly at expiry"
    );
    state.refresh_vision();
    assert!(
        state.vision(PlayerId(0)).salvage_incidents().is_empty(),
        "refresh prunes expired state instead of accumulating history"
    );
    assert_eq!(state.vision(PlayerId(0)), state.vision(PlayerId(1)));
}

#[test]
fn incident_memory_coalesces_and_evicts_deterministically() {
    let mut state = allied_incident_state();
    let repeated = TilePos::new(8, 3);
    state.record_salvage_incident(PlayerId(0), repeated, point(4));
    let first_expiry = state.vision(PlayerId(0)).salvage_incidents()[0].expires_at;
    state.tick += 7;
    state.record_salvage_incident(PlayerId(1), repeated, point(4));
    let incidents = state.vision(PlayerId(0)).salvage_incidents();
    assert_eq!(incidents.len(), 1);
    assert_eq!(incidents[0].expires_at, first_expiry + 7);
    state.record_salvage_incident(PlayerId(1), repeated, point(0));
    let incidents = state.vision(PlayerId(0)).salvage_incidents();
    assert_eq!(
        incidents
            .iter()
            .map(|incident| incident.from)
            .collect::<Vec<_>>(),
        [point(0), point(4)],
        "fire from a second point on one tile is a second record"
    );

    let mut state = allied_incident_state();
    for x in 0..=crate::stats::HARVEST_INCIDENT_CAP {
        state.record_salvage_incident(
            PlayerId(0),
            TilePos::new(i32::try_from(x).unwrap(), 3),
            point(0),
        );
    }
    let incidents = state.vision(PlayerId(0)).salvage_incidents();
    assert_eq!(incidents.len(), crate::stats::HARVEST_INCIDENT_CAP);
    assert_eq!(
        incidents[0].tile,
        TilePos::new(1, 3),
        "equal-expiry overflow evicts the site farthest from the newcomer"
    );
    assert!(
        incidents
            .windows(2)
            .all(|pair| pair[0].key() < pair[1].key())
    );
}

fn point(index: u8) -> chassis::compass::CompassPoint {
    chassis::compass::CompassPoint::try_from(index).expect("a compass point")
}

#[test]
fn indexed_building_knowledge_matches_the_fog_reference() {
    fn reference(state: &State, viewer: PlayerId, tile: TilePos) -> bool {
        let vision = state.vision(viewer);
        if vision.visible(tile) {
            return state
                .buildings_at(tile)
                .any(|building| !building.kind.is_stealthy() && !building.provisional());
        }
        let team = state.player(viewer).team;
        state.buildings.iter().any(|building| {
            !building.kind.is_stealthy()
                && !building.provisional()
                && state.player(building.player).team == team
                && building.contains(tile)
        }) || vision
            .ghosts()
            .iter()
            .any(|ghost| !ghost.kind.is_stealthy() && ghost.footprint().any(|t| t == tile))
    }

    let (mut state, _) = screened_source(false);
    let visible_site = TilePos::new(10, 4);
    assert!(state.vision(PlayerId(0)).visible(visible_site));
    state.place_building(PlayerId(1), BuildingKind::Turret, visible_site);

    let check = |state: &State| {
        let knowledge = GroundSalvageDanger::capture(state, PlayerId(0));
        for y in 0..state.map.height() {
            for x in 0..state.map.width() {
                let tile = TilePos::new(x, y);
                assert_eq!(
                    knowledge.known_building_blocked(tile),
                    reference(state, PlayerId(0), tile),
                    "{tile}"
                );
            }
        }
    };
    check(&state);

    state.refresh_vision();
    for unit in state
        .units
        .iter_mut()
        .filter(|unit| unit.player == PlayerId(0))
    {
        unit.pos = TilePos::new(2, 2).center();
    }
    state.refresh_vision();
    assert!(!state.vision(PlayerId(0)).visible(visible_site));
    assert!(
        state
            .vision(PlayerId(0))
            .ghosts()
            .iter()
            .any(|ghost| ghost.anchor == visible_site)
    );
    check(&state);
}

#[test]
fn known_building_projection_only_blocks_ground_claiming_footprints() {
    let mut state = allied_incident_state();
    let own_charge = TilePos::new(3, 4);
    let allied_charge = TilePos::new(6, 4);
    let allied_wall = TilePos::new(9, 4);
    let hostile_wall = TilePos::new(13, 4);
    let hostile_charge = TilePos::new(16, 4);
    state.place_building(PlayerId(0), BuildingKind::ScuttleCharge, own_charge);
    state.place_building(PlayerId(1), BuildingKind::ScuttleCharge, allied_charge);
    state.place_building(PlayerId(1), BuildingKind::Barricade, allied_wall);
    state.vision[0].ghosts.extend([
        GhostBuilding {
            kind: BuildingKind::Barricade,
            owner: PlayerId(2),
            anchor: hostile_wall,
            hp: BuildingKind::Barricade.base_stats().max_hp,
            built: true,
            tier: 0,
        },
        GhostBuilding {
            kind: BuildingKind::ScuttleCharge,
            owner: PlayerId(2),
            anchor: hostile_charge,
            hp: BuildingKind::ScuttleCharge.base_stats().max_hp,
            built: true,
            tier: 0,
        },
    ]);

    assert!(state.passable(own_charge));
    assert!(state.passable(allied_charge));
    assert!(!state.passable(allied_wall));
    let projection = GroundSalvageDanger::capture(&state, PlayerId(0));
    assert!(!projection.known_building_blocked(own_charge));
    assert!(!projection.known_building_blocked(allied_charge));
    assert!(projection.known_building_blocked(allied_wall));
    assert!(projection.known_building_blocked(hostile_wall));
    assert!(!projection.known_building_blocked(hostile_charge));
}

fn static_egress_danger() -> GroundSalvageDanger {
    let (state, _) = screened_source(false);
    let mut danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    danger.mobile.clear();
    danger.statics = vec![StaticGroundPressure {
        anchor: TilePos::new(10, 3),
        size: (2, 2),
        reach_sq: Fx::from_num(64),
    }];
    danger
}

#[test]
fn static_pressure_allows_egress_but_never_approach_or_new_entry() {
    let danger = static_egress_danger();
    let from = TilePos::new(7, 4);
    assert!(
        danger.contains(from),
        "the unsafe source remains ineligible for work"
    );
    assert!(danger.route_safe_from(from, TilePos::new(6, 4)));
    assert!(danger.route_safe_from(from, TilePos::new(7, 3)));
    assert!(!danger.route_safe_from(from, TilePos::new(8, 4)));
    assert!(!danger.route_safe_from(TilePos::new(0, 4), TilePos::new(3, 4)));
    assert!(danger.route_safe_from(from, TilePos::new(0, 4)));
}

#[test]
fn static_egress_cannot_approach_an_overlapping_gun_or_cross_radar_or_mobile_fire() {
    let from = TilePos::new(7, 4);
    let to = TilePos::new(6, 4);
    let mut overlap = static_egress_danger();
    overlap.statics.push(StaticGroundPressure {
        anchor: TilePos::new(0, 3),
        size: (2, 2),
        reach_sq: Fx::from_num(64),
    });
    assert!(!overlap.route_safe_from(from, to));
    let mut radar = static_egress_danger();
    radar.contacts.push(to);
    assert!(!radar.route_safe_from(from, to));
    let mut mobile = static_egress_danger();
    mobile.mobile.push(MobileGroundPressure {
        pos: to.center(),
        reach_sq: Fx::from_num(16),
        fire_sq: Fx::from_num(4),
        speed: Fx::lit("0.1"),
        strength: 100,
        hostile: true,
    });
    assert!(!mobile.route_safe_from(from, to));
}

/// A walk over every threat record, kept as the reference the coarse
/// cells must reproduce: `(mobile or radar, observed)`.
fn linear_threats(danger: &GroundSalvageDanger, source: TilePos) -> (bool, bool) {
    let point = source.center();
    let radar = danger.contacts.iter().any(|contact| {
        contact.chebyshev(source) <= crate::stats::RULES.harvest_radar_danger_radius
    });
    let (mut hostile, mut screen) = (0u64, 0u64);
    for pressure in &danger.mobile {
        if pressure.pos.dist_sq(point) <= pressure.reach_sq {
            if pressure.hostile {
                hostile = hostile.saturating_add(pressure.strength);
            } else {
                screen = screen.saturating_add(pressure.strength);
            }
        }
    }
    let mobile = radar || hostile > screen;
    let statics = danger.statics.iter().any(|pressure| {
        rect_closest_point(pressure.anchor, pressure.size, point).dist_sq(point)
            <= pressure.reach_sq
    });
    (mobile, mobile || statics)
}

#[test]
fn threat_cells_agree_with_a_walk_over_every_record() {
    let mut state = Scenario::skirmish().build().expect("skirmish builds");
    for _ in 0..90 {
        state.tick(&[]);
    }
    let mut danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    assert!(danger.incidents.is_empty());
    let (width, height) = (state.map.width(), state.map.height());
    let mut rng = chassis::rng::Pcg32::new(17, 3);
    let mut coordinate =
        |span: i32| i32::try_from(rng.next_u32() % u32::try_from(span + 8).unwrap()).unwrap() - 4;
    for _ in 0..160 {
        let (x, y) = (coordinate(width), coordinate(height));
        let reach = Fx::from_num(x.rem_euclid(9) + 1) + Fx::lit("0.3");
        danger.mobile.push(MobileGroundPressure {
            pos: TilePos::new(x, y).center() + Vec2Fx::new(Fx::lit("0.2"), -Fx::lit("0.4")),
            reach_sq: reach * reach,
            fire_sq: Fx::ONE,
            speed: Fx::lit("0.1"),
            strength: (y.rem_euclid(7) as u64 + 1) * 40,
            hostile: x % 2 == 0,
        });
    }
    for _ in 0..40 {
        let (x, y) = (coordinate(width), coordinate(height));
        let reach = Fx::from_num(y.rem_euclid(3) + 1);
        danger.statics.push(StaticGroundPressure {
            anchor: TilePos::new(x, y),
            size: (x.rem_euclid(3) + 1, y.rem_euclid(2) + 1),
            reach_sq: reach * reach,
        });
    }
    for _ in 0..6 {
        let (x, y) = (coordinate(width), coordinate(height));
        danger.contacts.push(TilePos::new(x, y));
    }

    let froms = [
        TilePos::new(0, 0),
        TilePos::new(width / 2, height / 2),
        TilePos::new(width - 1, 3),
    ];
    let (mut dangerous, mut safe) = (0, 0);
    for y in -2..=height + 1 {
        for x in -2..=width + 1 {
            let tile = TilePos::new(x, y);
            let (mobile, observed) = linear_threats(&danger, tile);
            assert_eq!(danger.mobile_or_radar_contains(tile), mobile, "{tile:?}");
            assert_eq!(danger.compute_observed_contains(tile), observed, "{tile:?}");
            for from in froms {
                let approaches = danger.statics.iter().any(|pressure| {
                    let next = rect_closest_point(pressure.anchor, pressure.size, tile.center())
                        .dist_sq(tile.center());
                    next <= pressure.reach_sq
                        && next
                            < rect_closest_point(pressure.anchor, pressure.size, from.center())
                                .dist_sq(from.center())
                });
                assert_eq!(
                    danger.route_safe_from(from, tile),
                    !(observed && (mobile || approaches)),
                    "{from:?} -> {tile:?}"
                );
            }
            dangerous += usize::from(observed);
            safe += usize::from(!observed);
        }
    }
    assert!(
        dangerous > 0 && safe > 0,
        "{dangerous} dangerous, {safe} safe"
    );
}

#[test]
fn a_remembered_gun_endangers_salvage_out_to_its_remembered_tier() {
    let anchor = TilePos::new(12, 3);
    let near = TilePos::new(16, 3);
    let far = TilePos::new(19, 3);
    let danger = |tier: u8| {
        let mut state = allied_incident_state();
        state.vision[0].ghosts.push(GhostBuilding {
            kind: BuildingKind::Turret,
            owner: PlayerId(2),
            anchor,
            hp: BuildingKind::Turret.tier_stats(tier).max_hp,
            built: true,
            tier,
        });
        let knowledge = GroundSalvageDanger::capture(&state, PlayerId(0));
        (knowledge.contains(near), knowledge.contains(far))
    };
    assert_eq!(danger(0), (true, false), "a Turret reaches the near tile");
    assert_eq!(danger(2), (true, true), "a Bulwark reaches further");
}

#[test]
fn a_scout_trusts_no_screen() {
    let (state, source) = screened_source(false);
    let danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    assert!(!danger.contains(source), "the worker's escort covers it");
    assert!(
        danger.scout_contains(source),
        "a scout keeps out all the same"
    );
}

#[test]
fn a_scout_backs_away_from_mobile_fire_but_never_toward_it() {
    let mut danger = static_egress_danger();
    danger.statics.clear();
    danger.mobile.push(MobileGroundPressure {
        pos: TilePos::new(10, 4).center(),
        reach_sq: Fx::from_num(16),
        fire_sq: Fx::from_num(4),
        speed: Fx::lit("0.1"),
        strength: 100,
        hostile: true,
    });
    let from = TilePos::new(8, 4);
    assert!(danger.scout_contains(from));
    assert!(danger.scout_route_safe_from(from, TilePos::new(7, 4)));
    assert!(danger.scout_route_safe_from(from, TilePos::new(8, 2)));
    assert!(!danger.scout_route_safe_from(from, TilePos::new(9, 4)));
    assert!(
        !danger.route_safe_from(from, TilePos::new(7, 4)),
        "a worker still treats mobile fire as a wall"
    );
    let outside = TilePos::new(5, 4);
    assert!(!danger.scout_route_safe_from(outside, TilePos::new(6, 4)));
    assert!(danger.scout_route_safe_from(outside, TilePos::new(5, 3)));
}

#[test]
fn every_scout_step_beside_a_charge_opens_the_distance() {
    let mut danger = static_egress_danger();
    danger.statics.clear();
    danger.charges.push(TilePos::new(10, 4));
    let near = TilePos::new(9, 4);
    assert!(danger.scout_contains(TilePos::new(8, 2)));
    assert!(!danger.scout_contains(TilePos::new(7, 4)));
    assert!(danger.scout_route_safe_from(near, TilePos::new(8, 4)));
    assert!(
        !danger.scout_route_safe_from(TilePos::new(8, 4), TilePos::new(8, 3)),
        "sliding sideways beside a charge cuts too close"
    );
    assert!(danger.scout_route_safe_from(TilePos::new(8, 4), TilePos::new(7, 4)));
}

#[test]
fn cached_scout_queries_match_the_snapshot_predicate() {
    let (state, _) = screened_source(true);
    let mut danger = GroundSalvageDanger::capture(&state, PlayerId(0));
    danger.charges.push(TilePos::new(4, 2));
    danger.incidents.push(TilePos::new(15, 6));
    for y in -1..=state.map.height() {
        for x in -1..=state.map.width() {
            let tile = TilePos::new(x, y);
            let reference = danger.scout_threatened(tile, None, None);
            assert_eq!(danger.scout_contains(tile), reference, "{tile}");
            assert_eq!(danger.scout_contains(tile), reference, "cached {tile}");
        }
    }
}

#[test]
fn indexed_charges_agree_with_a_walk_over_every_charge() {
    let mut danger = static_egress_danger();
    danger.statics.clear();
    danger.contacts.clear();
    danger.incidents.clear();
    let (width, height) = (danger.width, danger.height);
    let mut rng = chassis::rng::Pcg32::new(23, 5);
    let mut coordinate =
        |span: i32| i32::try_from(rng.next_u32() % u32::try_from(span + 8).unwrap()).unwrap() - 4;
    for _ in 0..12 {
        let (x, y) = (coordinate(width), coordinate(height));
        danger.charges.push(TilePos::new(x, y));
    }
    let radius = crate::stats::RULES.scout_charge_avoid_radius;
    let froms = [TilePos::new(0, 0), TilePos::new(width / 2, height / 2)];
    for y in -2..=height + 1 {
        for x in -2..=width + 1 {
            let tile = TilePos::new(x, y);
            let near = |from: Option<TilePos>| {
                danger.charges.iter().any(|charge| {
                    let next = charge.chebyshev(tile);
                    next <= radius && from.is_none_or(|from| next <= charge.chebyshev(from))
                })
            };
            assert_eq!(
                danger.scout_threatened(tile, None, None),
                near(None),
                "{tile}"
            );
            for from in froms {
                assert_eq!(
                    danger.scout_threatened(tile, Some(from), None),
                    near(Some(from)),
                    "{from} -> {tile}"
                );
            }
        }
    }
}

#[test]
fn a_full_incident_memory_evicts_the_mirrored_site_after_a_half_turn() {
    // Sixty-two incidents crowd the newcomer at (11, 5), and two more lie
    // five tiles either side of it, all expiring together. The half-turned
    // memory must drop the half-turned one of the two.
    let (width, height) = (24, 11);
    let newcomer = TilePos::new(11, 5);
    let near: Vec<TilePos> = (0..height)
        .flat_map(|y| (0..width).map(move |x| TilePos::new(x, y)))
        .filter(|&tile| tile != newcomer && tile.center().dist_sq(newcomer.center()) < 25)
        .take(crate::stats::HARVEST_INCIDENT_CAP - 2)
        .collect();
    assert_eq!(near.len(), crate::stats::HARVEST_INCIDENT_CAP - 2);
    let far = [newcomer.offset(-5, 0), newcomer.offset(5, 0)];
    let survivors = |turn: &dyn Fn(TilePos) -> TilePos| {
        let mut view = Vision::new(width, height);
        for &tile in near.iter().chain(&far).chain([&newcomer]) {
            view.remember_salvage_incident(turn(tile), point(0), 100);
        }
        view.salvage_incidents()
            .iter()
            .map(|incident| incident.tile)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let half_turn = |tile: TilePos| TilePos::new(width - 1 - tile.x, height - 1 - tile.y);
    let kept = survivors(&|tile| tile);
    assert!(kept.contains(&newcomer));
    assert_eq!(
        kept.iter()
            .copied()
            .map(half_turn)
            .collect::<std::collections::BTreeSet<_>>(),
        survivors(&half_turn)
    );
}

#[test]
fn a_full_incident_memory_evicts_the_mirrored_point_on_one_tile_after_a_half_turn() {
    // The two records farthest from the newcomer share a tile and differ
    // only in the point their fire came from. The half-turned memory must
    // drop the half-turned record of the two.
    let (width, height) = (24, 11);
    let newcomer = TilePos::new(11, 5);
    let near: Vec<TilePos> = (0..height)
        .flat_map(|y| (0..width).map(move |x| TilePos::new(x, y)))
        .filter(|&tile| tile != newcomer && tile.center().dist_sq(newcomer.center()) < 25)
        .take(crate::stats::HARVEST_INCIDENT_CAP - 2)
        .collect();
    let far = newcomer.offset(0, -5);
    let half_turn = |tile: TilePos| TilePos::new(width - 1 - tile.x, height - 1 - tile.y);
    let survivors = |turned: bool| {
        let place = |tile: TilePos, from: chassis::compass::CompassPoint| {
            if turned {
                (half_turn(tile), from.opposite())
            } else {
                (tile, from)
            }
        };
        let mut view = Vision::new(width, height);
        let records = near.iter().map(|&tile| (tile, point(0))).chain([
            (far, point(2)),
            (far, point(6)),
            (newcomer, point(0)),
        ]);
        for (tile, from) in records {
            let (tile, from) = place(tile, from);
            view.remember_salvage_incident(tile, from, 100);
        }
        view.salvage_incidents()
            .iter()
            .map(|incident| (incident.tile, incident.from))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let kept = survivors(false);
    assert_eq!(
        kept.iter().filter(|(tile, _)| *tile == far).count(),
        1,
        "premise: one of the two records on the far tile goes"
    );
    assert_eq!(
        kept.iter()
            .map(|&(tile, from)| (half_turn(tile), from.opposite()))
            .collect::<std::collections::BTreeSet<_>>(),
        survivors(true)
    );
}

#[test]
fn only_its_fire_presses_a_scout_that_outruns_an_enemy() {
    let mut danger = static_egress_danger();
    danger.statics.clear();
    // Four tiles of reach, two of them fire plus the scout's cushion.
    danger.mobile.push(MobileGroundPressure {
        pos: TilePos::new(10, 4).center(),
        reach_sq: Fx::from_num(16),
        fire_sq: Fx::from_num(4),
        speed: Fx::lit("0.1"),
        strength: 100,
        hostile: true,
    });
    let (band, fire) = (TilePos::new(7, 4), TilePos::new(9, 4));
    let (faster, slower) = (Fx::lit("0.2"), Fx::lit("0.05"));
    assert!(danger.scout_contains(band) && danger.scout_contains(fire));
    assert!(!danger.scout_pressed(band, faster), "it outruns the enemy");
    assert!(danger.scout_pressed(fire, faster), "but not its fire");
    assert!(
        danger.scout_pressed(band, slower),
        "a slower scout backs off"
    );
}
