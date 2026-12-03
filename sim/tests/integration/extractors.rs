//! Derelict Extractor frames: the contestable economy. The map authors
//! 2x2 frames ('E'); an Extractor rebuilds only there, nothing else may
//! pave a frame over, the machine earns a fixed remote yield that nearby
//! Foundry support improves, its Deep Bore upgrade triples that yield, and
//! its death re-derelicts the frame for whoever holds the ground next.

use crate::common;
use common::{CommandExt, building_id, cmd, orders, players};

use aftermine_sim::command::RejectReason;
use aftermine_sim::scenario::{BuildingSpec, ScenarioMode, UnitSpec};
use aftermine_sim::stats::BuildingKind;
use aftermine_sim::{
    Command, Event, ExtractorSupport, PlayerCommand, PlayerId, Scenario, State, UnitKind,
};
use chassis::grid::TilePos;

/// A 20x10 arena with one frame mid-field ('E' anchor at (9, 4)).
fn arena(scrap: u32, units: Vec<UnitSpec>, buildings: Vec<BuildingSpec>) -> Scenario {
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "extractor-arena".into(),
        map: vec![
            "####################".into(),
            "#1.................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#........E.........#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#...............2..#".into(),
            "#..................#".into(),
            "####################".into(),
        ],
        players: players(scrap),
        units,
        buildings,
        meta: None,
    }
}

fn build(
    player: u8,
    builder: aftermine_sim::UnitId,
    kind: BuildingKind,
    anchor: TilePos,
) -> PlayerCommand {
    cmd(player, orders::build([builder], kind, anchor))
}

fn harvester(player: u8, x: i32, y: i32) -> UnitSpec {
    common::unit(player, UnitKind::Harvester, x, y)
}

const FRAME: TilePos = TilePos { x: 9, y: 4 };

const FOG_FRAME: TilePos = TilePos { x: 16, y: 4 };

const SUPPORT_FRAME: TilePos = TilePos { x: 20, y: 5 };
const SUPPORT_FOUNDRY: TilePos = TilePos { x: 11, y: 5 };

fn support_arena(
    scrap: u32,
    mut units: Vec<UnitSpec>,
    mut buildings: Vec<BuildingSpec>,
) -> Scenario {
    let width = 42usize;
    let height = 22usize;
    let mut tiles = vec![vec!['.'; width]; height];
    tiles[0].fill('#');
    tiles[height - 1].fill('#');
    for row in &mut tiles {
        row[0] = '#';
        row[width - 1] = '#';
    }
    tiles[1][1] = '1';
    tiles[18][38] = '2';
    tiles[SUPPORT_FRAME.y as usize][SUPPORT_FRAME.x as usize] = 'E';

    units.push(harvester(0, 10, 4));
    buildings.insert(
        0,
        common::building(0, BuildingKind::Extractor, SUPPORT_FRAME.x, SUPPORT_FRAME.y),
    );
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "extractor-support-arena".into(),
        map: tiles
            .into_iter()
            .map(|row| row.into_iter().collect())
            .collect(),
        players: players(scrap),
        units,
        buildings,
        meta: None,
    }
}

fn building(player: u8, kind: BuildingKind, anchor: TilePos) -> BuildingSpec {
    common::building(player, kind, anchor.x, anchor.y)
}

fn extractor_id(state: &State) -> aftermine_sim::BuildingId {
    building_id(state, |building| {
        building.player == PlayerId(0) && building.kind == BuildingKind::Extractor
    })
}

fn earnings_over(mut state: State, start: u64, ticks: u64) -> u32 {
    if start != state.current_tick() {
        let mut value = serde_json::to_value(&state).unwrap();
        value["tick"] = serde_json::json!(start);
        state = serde_json::from_value(value).unwrap();
    }
    let before = state.player(PlayerId(0)).scrap;
    for _ in 0..ticks {
        state.tick(&[]);
    }
    state.player(PlayerId(0)).scrap - before
}

/// A wider field where the frame begins outside seat zero's Foundry sight.
fn fog_arena(units: Vec<UnitSpec>) -> Scenario {
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "extractor-fog-arena".into(),
        map: vec![
            "################################".into(),
            "#1..........................2..#".into(),
            "#..............................#".into(),
            "#..............................#".into(),
            "#...............E..............#".into(),
            "#..............................#".into(),
            "#..............................#".into(),
            "#..............................#".into(),
            "#..............................#".into(),
            "################################".into(),
        ],
        players: players(1_000),
        units,
        buildings: vec![],
        meta: None,
    }
}

#[test]
fn the_frame_parses_stays_walkable_and_renders() {
    let state = arena(100, vec![], vec![]).build().unwrap();
    assert_eq!(state.map().extractor_frames(), &[FRAME]);
    assert!(state.map().is_extractor_frame(FRAME));
    assert!(state.map().tile_in_extractor_frame(TilePos::new(10, 5)));
    assert!(!state.map().tile_in_extractor_frame(TilePos::new(11, 4)));
    // A collapsed hulk is rubble you can drive over.
    for dy in 0..2 {
        for dx in 0..2 {
            assert!(state.passable(FRAME.offset(dx, dy)));
        }
    }
    let rows = state.map().ascii_rows();
    assert_eq!(rows[4].chars().nth(9), Some('E'));
}

#[test]
fn a_known_frame_snaps_every_visible_tile_without_revealing_an_unknown_one() {
    let unseen = fog_arena(vec![]).build().unwrap();
    let bottom_right = FOG_FRAME.offset(1, 1);
    assert_eq!(
        unseen.canonical_build_anchor(PlayerId(0), BuildingKind::Extractor, bottom_right),
        bottom_right,
        "an undiscovered frame must not pull the cursor toward itself"
    );

    let known = fog_arena(vec![harvester(0, FOG_FRAME.x - 2, FOG_FRAME.y)])
        .build()
        .unwrap();
    for dy in 0..2 {
        for dx in 0..2 {
            assert_eq!(
                known.canonical_build_anchor(
                    PlayerId(0),
                    BuildingKind::Extractor,
                    FOG_FRAME.offset(dx, dy),
                ),
                FOG_FRAME,
                "every tile painted as one frame snaps to its authored anchor"
            );
        }
    }
    assert_eq!(
        known.canonical_build_anchor(PlayerId(0), BuildingKind::Turret, bottom_right),
        bottom_right,
        "ordinary buildings keep ordinary tile anchors"
    );
}

#[test]
fn placement_reasons_do_not_disclose_frames_in_unexplored_ground() {
    let state = fog_arena(vec![]).build().unwrap();
    assert!(
        aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0))
            .known_frames
            .is_empty()
    );
    let unknown_elsewhere = TilePos::new(23, 4);

    for anchor in [FOG_FRAME, FOG_FRAME.offset(1, 1), unknown_elsewhere] {
        assert_eq!(
            state.place_refusal(PlayerId(0), BuildingKind::Extractor, anchor),
            Some(aftermine_sim::PlaceRefusal::Fog),
            "strict placement says only that the ground is unseen at {anchor:?}"
        );
        assert_eq!(
            state.place_intent_refusal(PlayerId(0), BuildingKind::Extractor, anchor, &[]),
            Some(aftermine_sim::PlaceRefusal::Fog),
            "deferred placement says only that the ground is unexplored at {anchor:?}"
        );
    }
    assert_eq!(
        state.place_refusal(PlayerId(0), BuildingKind::Turret, FOG_FRAME),
        Some(aftermine_sim::PlaceRefusal::Fog),
        "strict placement cannot reveal that a normal footprint overlaps the hidden frame"
    );
    assert_eq!(
        state.place_intent_refusal(PlayerId(0), BuildingKind::Turret, FOG_FRAME, &[]),
        Some(aftermine_sim::PlaceRefusal::Fog),
        "deferred placement cannot reveal that a normal footprint overlaps the hidden frame"
    );
}

#[test]
fn one_explored_corner_allows_deferred_extractor_construction() {
    for (x, y) in [(10, 4), (10, 5), (23, 4), (23, 5)] {
        for remembered in [false, true] {
            let mut state = fog_arena(vec![harvester(0, x, y)]).build().unwrap();
            let worker = state.units()[0].id;
            if remembered {
                state.tick(&[cmd(
                    0,
                    orders::run(
                        [worker],
                        TilePos::new(if x < FOG_FRAME.x { 3 } else { 27 }, y),
                    ),
                )]);
                for _ in 0..200 {
                    state.tick(&[]);
                }
            }
            let tiles = (0..2)
                .flat_map(|dy| (0..2).map(move |dx| FOG_FRAME.offset(dx, dy)))
                .collect::<Vec<_>>();
            let explored: Vec<_> = tiles
                .iter()
                .copied()
                .filter(|tile| state.vision(PlayerId(0)).explored(*tile))
                .collect();
            assert_eq!(explored.len(), 1, "only one corner was discovered");
            assert_eq!(
                aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0))
                    .known_frames,
                vec![FOG_FRAME]
            );
            assert_eq!(state.vision(PlayerId(0)).visible(explored[0]), !remembered);
            assert_eq!(
                state.canonical_build_anchor(PlayerId(0), BuildingKind::Extractor, explored[0]),
                FOG_FRAME
            );
            assert_eq!(
                state.place_intent_refusal(PlayerId(0), BuildingKind::Extractor, FOG_FRAME, &[]),
                None
            );
            assert_eq!(
                state.place_refusal(PlayerId(0), BuildingKind::Extractor, FOG_FRAME),
                Some(aftermine_sim::PlaceRefusal::Fog)
            );
            assert_eq!(
                state.place_intent_refusal(PlayerId(0), BuildingKind::Fabricator, FOG_FRAME, &[]),
                Some(aftermine_sim::PlaceRefusal::Fog)
            );
            let bank = state.player(PlayerId(0)).scrap;
            state.tick(&[cmd(
                0,
                orders::build([worker], BuildingKind::Extractor, FOG_FRAME).deferred(),
            )]);
            let site = state
                .buildings()
                .iter()
                .find(|b| b.anchor == FOG_FRAME)
                .unwrap();
            let site_id = site.id;
            assert!(site.provisional());
            assert_eq!(site.construction_progress().unwrap_or(0), 0);
            assert_eq!(state.player(PlayerId(0)).scrap, bank - 100);
            state.validate_invariants().unwrap();
            let mut restored: State =
                serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
            restored.validate_invariants().unwrap();
            for _ in 0..1_000 {
                state.tick(&[]);
                restored.tick(&[]);
                if state.building(site_id).unwrap().built() {
                    break;
                }
            }
            assert!(state.building(site_id).unwrap().built());
            assert_eq!(state.hash(), restored.hash());
        }
    }
}

#[test]
fn one_visible_corner_discloses_an_enemy_extractor_site() {
    let mut state = fog_arena(vec![harvester(0, 10, 4), harvester(1, 19, 4)])
        .build()
        .unwrap();
    let enemy = state.units()[1].id;
    state.tick(&[build(1, enemy, BuildingKind::Extractor, FOG_FRAME)]);
    let site = state
        .buildings()
        .iter()
        .find(|b| b.anchor == FOG_FRAME)
        .unwrap();
    assert!(!site.built());
    assert!(!site.provisional());
    assert!(state.vision(PlayerId(0)).visible(FOG_FRAME));
    assert!(!state.vision(PlayerId(0)).explored(FOG_FRAME.offset(1, 1)));
    assert!(state.building_apparent(PlayerId(0), site));
    assert!(state.extractor_frame_claim_known(PlayerId(0), FOG_FRAME));
    assert_eq!(
        state.place_intent_refusal(PlayerId(0), BuildingKind::Extractor, FOG_FRAME, &[]),
        Some(aftermine_sim::PlaceRefusal::Building)
    );
    let observer = state.units()[0].id;
    state.tick(&[cmd(0, orders::run([observer], TilePos::new(3, 4)))]);
    for _ in 0..200 {
        state.tick(&[]);
    }
    assert!(!state.vision(PlayerId(0)).visible(FOG_FRAME));
    assert!(state.extractor_frame_claim_known(PlayerId(0), FOG_FRAME));
    assert_eq!(
        state.place_intent_refusal(PlayerId(0), BuildingKind::Extractor, FOG_FRAME, &[]),
        Some(aftermine_sim::PlaceRefusal::Building)
    );
}

#[test]
fn an_unseen_unit_on_a_discovered_frame_only_blocks_when_revealed() {
    for occupied in [false, true] {
        let mut units = vec![harvester(0, 10, 4)];
        if occupied {
            units.push(harvester(1, 17, 5));
        }
        let mut state = fog_arena(units).build().unwrap();
        let worker = state.units()[0].id;
        assert!(!state.vision(PlayerId(0)).visible(FOG_FRAME.offset(1, 1)));
        assert_eq!(
            state.place_intent_refusal(PlayerId(0), BuildingKind::Extractor, FOG_FRAME, &[]),
            None
        );
        state.tick(&[cmd(
            0,
            orders::build([worker], BuildingKind::Extractor, FOG_FRAME).deferred(),
        )]);
        let site = state
            .buildings()
            .iter()
            .find(|b| b.anchor == FOG_FRAME)
            .unwrap();
        let site_id = site.id;
        assert!(site.provisional());
        assert_eq!(state.player(PlayerId(0)).scrap, 900);
        let mut events = Vec::new();
        for _ in 0..200 {
            events.extend(state.tick(&[]).events);
            if state
                .building(site_id)
                .is_none_or(|site| !site.provisional())
            {
                break;
            }
        }
        if occupied {
            assert!(state.building(site_id).is_none());
            assert_eq!(state.player(PlayerId(0)).scrap, 1_000);
            assert!(events.iter().any(|event| matches!(event,
                Event::BuildCancelled { building, refund: 100, .. } if *building == site_id
            )));
        } else {
            assert!(!state.building(site_id).unwrap().provisional());
        }
        state.validate_invariants().unwrap();
    }
}

#[test]
fn an_unseen_enemy_claim_does_not_replace_the_remembered_frame() {
    let mut state = fog_arena(vec![
        harvester(0, FOG_FRAME.x - 2, FOG_FRAME.y),
        harvester(1, FOG_FRAME.x + 3, FOG_FRAME.y),
    ])
    .build()
    .unwrap();
    let scout = state.units()[0].id;
    let enemy_builder = state.units()[1].id;
    assert!(state.vision(PlayerId(0)).explored(FOG_FRAME));
    assert!(state.vision(PlayerId(0)).visible(FOG_FRAME));

    state.tick(&[cmd(0, orders::run([scout], TilePos::new(3, 7)))]);
    // A hostile claim is known through any visible footprint tile, so the
    // whole 2x2 frame has to leave sight, not just its anchor.
    let frame_tiles = [
        FOG_FRAME,
        FOG_FRAME.offset(1, 0),
        FOG_FRAME.offset(0, 1),
        FOG_FRAME.offset(1, 1),
    ];
    for _ in 0..1_000 {
        if frame_tiles
            .iter()
            .all(|tile| !state.vision(PlayerId(0)).visible(*tile))
        {
            break;
        }
        state.tick(&[]);
    }
    assert!(state.vision(PlayerId(0)).explored(FOG_FRAME));
    assert!(
        frame_tiles
            .iter()
            .all(|tile| !state.vision(PlayerId(0)).visible(*tile))
    );
    assert!(
        state
            .vision(PlayerId(0))
            .ghosts()
            .iter()
            .all(|ghost| ghost.anchor != FOG_FRAME)
    );

    state.tick(&[build(1, enemy_builder, BuildingKind::Extractor, FOG_FRAME)]);
    assert!(
        state
            .buildings()
            .iter()
            .any(|building| building.player == PlayerId(1) && building.anchor == FOG_FRAME),
        "the hidden opponent really claimed the frame"
    );
    assert!(
        !state.extractor_frame_claim_known(PlayerId(0), FOG_FRAME),
        "an unobserved hostile claim must not erase the frame from memory"
    );
}

#[test]
fn enemy_provisional_extractor_keeps_the_visible_frame_available_until_activation() {
    let mut state = fog_arena(vec![harvester(0, 14, 4), harvester(1, 19, 4)])
        .build()
        .unwrap();
    let observer = state.units()[0].id;
    let enemy_builder = state.units()[1].id;
    state.tick(&[cmd(1, orders::run([enemy_builder], TilePos::new(26, 7)))]);
    for _ in 0..500 {
        state.tick(&[]);
    }
    for dy in 0..2 {
        for dx in 0..2 {
            let tile = FOG_FRAME.offset(dx, dy);
            assert!(state.vision(PlayerId(0)).visible(tile));
            assert!(state.vision(PlayerId(1)).explored(tile));
            assert!(!state.vision(PlayerId(1)).visible(tile));
        }
    }
    state.tick(&[cmd(
        1,
        orders::build([enemy_builder], BuildingKind::Extractor, FOG_FRAME).deferred(),
    )]);
    let site = state
        .buildings()
        .iter()
        .find(|building| building.anchor == FOG_FRAME)
        .unwrap();
    let site_id = site.id;
    assert!(site.provisional());
    assert!(!state.building_apparent(PlayerId(0), site));
    assert!(!state.extractor_frame_claim_known(PlayerId(0), FOG_FRAME));
    assert!(state.extractor_frame_claim_known(PlayerId(1), FOG_FRAME));
    assert!(state.can_place(PlayerId(0), BuildingKind::Extractor, FOG_FRAME));

    let mut contested = state.clone();
    contested.tick(&[build(0, observer, BuildingKind::Extractor, FOG_FRAME)]);
    assert!(contested.buildings().iter().any(|building| {
        building.anchor == FOG_FRAME && building.player == PlayerId(0) && !building.provisional()
    }));
    assert!(contested.extractor_frame_claim_known(PlayerId(0), FOG_FRAME));
    let mut events = Vec::new();
    for _ in 0..500 {
        events.extend(contested.tick(&[]).events);
        if contested.building(site_id).is_none() {
            break;
        }
    }
    assert!(events.iter().any(|event| matches!(
        event,
        Event::BuildCancelled { building, player, refund: 100 }
            if *building == site_id && *player == PlayerId(1)
    )));
    contested.validate_invariants().unwrap();

    for _ in 0..500 {
        state.tick(&[]);
        if !state.building(site_id).unwrap().provisional() {
            break;
        }
    }
    let site = state.building(site_id).unwrap();
    assert!(!site.provisional());
    assert!(!site.built());
    assert_eq!(site.construction_progress().unwrap_or(0), 0);
    assert!(state.building_apparent(PlayerId(0), site));
    assert!(state.extractor_frame_claim_known(PlayerId(0), FOG_FRAME));
    assert!(!state.can_place(PlayerId(0), BuildingKind::Extractor, FOG_FRAME));
    state.tick(&[cmd(1, Command::Cancel { building: site_id })]);
    assert!(state.building(site_id).is_none());
    assert!(!state.extractor_frame_claim_known(PlayerId(0), FOG_FRAME));
    state.validate_invariants().unwrap();
}

#[test]
fn an_extractor_stands_only_on_its_frame_and_nothing_paves_one() {
    let mut state = arena(1_000, vec![harvester(0, 5, 4)], vec![])
        .build()
        .unwrap();
    let builder = state.units()[0].id;

    // Off-frame: refused.
    let report = state.tick(&[build(
        0,
        builder,
        BuildingKind::Extractor,
        TilePos::new(3, 3),
    )]);
    assert!(
        report
            .events
            .iter()
            .any(|e| matches!(e, Event::CommandRejected { .. })),
        "an extractor away from any frame is refused"
    );

    // A turret overlapping the frame: refused — the ground stays
    // contestable forever.
    let report = state.tick(&[build(0, builder, BuildingKind::Turret, TilePos::new(10, 5))]);
    assert!(
        report
            .events
            .iter()
            .any(|e| matches!(e, Event::CommandRejected { .. })),
        "nothing may pave over a frame"
    );

    // On the frame: the restoration site stands.
    state.tick(&[build(0, builder, BuildingKind::Extractor, FRAME)]);
    assert!(
        state
            .buildings()
            .iter()
            .any(|b| b.kind == BuildingKind::Extractor && b.anchor == FRAME && !b.built()),
        "the restoration site stands on the frame"
    );
}

#[test]
fn foundry_support_uses_footprint_distance_and_requires_the_same_owner() {
    let at_boundary = support_arena(
        0,
        vec![],
        vec![building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY)],
    )
    .build()
    .unwrap();
    let extractor = extractor_id(&at_boundary);
    let foundry = building_id(&at_boundary, |building| {
        building.kind == BuildingKind::Foundry && building.anchor == SUPPORT_FOUNDRY
    });
    assert_eq!(
        state_income(&at_boundary, extractor),
        ExtractorSupport::Supported,
        "anchors are nine tiles apart, but the 2x2 footprints are exactly eight apart"
    );
    assert!(at_boundary.extractor_supported_by(extractor, foundry));

    let outside = support_arena(
        0,
        vec![],
        vec![building(
            0,
            BuildingKind::Foundry,
            SUPPORT_FOUNDRY.offset(-1, 0),
        )],
    )
    .build()
    .unwrap();
    let extractor = extractor_id(&outside);
    assert_eq!(state_income(&outside, extractor), ExtractorSupport::Remote);

    let wrong_owner = support_arena(
        0,
        vec![],
        vec![building(1, BuildingKind::Foundry, SUPPORT_FOUNDRY)],
    )
    .build()
    .unwrap();
    let extractor = extractor_id(&wrong_owner);
    let enemy_foundry = building_id(&wrong_owner, |building| {
        building.kind == BuildingKind::Foundry && building.anchor == SUPPORT_FOUNDRY
    });
    assert_eq!(
        state_income(&wrong_owner, extractor),
        ExtractorSupport::Remote,
        "an enemy forward base cannot develop this owner's claim"
    );
    assert!(!wrong_owner.extractor_supported_by(extractor, enemy_foundry));
}

fn state_income(state: &State, extractor: aftermine_sim::BuildingId) -> ExtractorSupport {
    state
        .extractor_income(extractor)
        .expect("the authored Extractor is completed and living")
        .support()
}

#[test]
fn extractor_yield_is_fixed_and_foundry_support_does_not_stack() {
    let remote = support_arena(0, vec![], vec![]).build().unwrap();
    let supported = support_arena(
        0,
        vec![],
        vec![building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY)],
    )
    .build()
    .unwrap();
    let twice_supported = support_arena(
        0,
        vec![],
        vec![
            building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY),
            building(0, BuildingKind::Foundry, TilePos::new(20, 14)),
        ],
    )
    .build()
    .unwrap();

    assert_eq!(
        remote
            .extractor_income(extractor_id(&remote))
            .unwrap()
            .scrap_per_minute(),
        120
    );
    assert_eq!(
        supported
            .extractor_income(extractor_id(&supported))
            .unwrap()
            .scrap_per_minute(),
        180
    );
    for start in [0, 24_000] {
        assert_eq!(
            earnings_over(remote.clone(), start, 20),
            2,
            "remote yield must remain 120/min at tick {start}"
        );
        assert_eq!(
            earnings_over(supported.clone(), start, 20),
            3,
            "supported yield must remain 180/min at tick {start}"
        );
        assert_eq!(
            earnings_over(twice_supported.clone(), start, 20),
            3,
            "a second nearby Foundry must not stack at tick {start}"
        );
    }
}

#[test]
fn an_unfinished_foundry_does_not_support_until_construction_completes() {
    let mut state = support_arena(
        1_000,
        vec![],
        vec![building(0, BuildingKind::Fabricator, TilePos::new(5, 5))],
    )
    .build()
    .unwrap();
    let extractor = extractor_id(&state);
    let builder = state.units()[0].id;

    state.tick(&[build(0, builder, BuildingKind::Foundry, SUPPORT_FOUNDRY)]);
    let expansion = state
        .buildings()
        .iter()
        .find(|building| {
            building.kind == BuildingKind::Foundry && building.anchor == SUPPORT_FOUNDRY
        })
        .expect("the legal expansion command places a site");
    assert!(!expansion.built());
    let expansion = expansion.id;
    assert_eq!(state_income(&state, extractor), ExtractorSupport::Remote);

    for _ in 0..1_000 {
        if state
            .building(expansion)
            .is_some_and(aftermine_sim::Building::built)
        {
            break;
        }
        state.tick(&[]);
    }
    assert!(
        state
            .building(expansion)
            .is_some_and(aftermine_sim::Building::built),
        "the adjacent Harvester completes the expansion"
    );
    assert_eq!(state_income(&state, extractor), ExtractorSupport::Supported);
}

#[test]
fn destroying_the_supporting_foundry_returns_the_extractor_to_remote_yield() {
    let attackers = (0..3)
        .map(|offset| common::unit(1, UnitKind::Avalanche, 25, 4 + offset))
        .chain(std::iter::once(common::unit(1, UnitKind::Talon, 15, 5)))
        .collect();
    let state = support_arena(
        0,
        attackers,
        vec![building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY)],
    )
    .build()
    .unwrap();
    // The home Harvester stands by rather than welding the Foundry back up.
    let workers: Vec<_> = state
        .units()
        .iter()
        .filter(|unit| unit.player == PlayerId(0) && unit.kind == UnitKind::Harvester)
        .map(|unit| unit.id)
        .collect();
    let mut state = common::idle_welds_off(&state, &workers);
    let extractor = extractor_id(&state);
    let expansion = building_id(&state, |building| {
        building.kind == BuildingKind::Foundry && building.anchor == SUPPORT_FOUNDRY
    });
    let artillery = state
        .units()
        .iter()
        .filter(|unit| unit.player == PlayerId(1) && unit.kind == UnitKind::Avalanche)
        .map(|unit| unit.id)
        .collect::<Vec<_>>();
    assert_eq!(state_income(&state, extractor), ExtractorSupport::Supported);

    state.tick(&[cmd(
        1,
        orders::attack(artillery, aftermine_sim::Target::Building(expansion)),
    )]);
    for _ in 0..2_000 {
        if state.building(expansion).is_none() {
            break;
        }
        state.tick(&[]);
    }
    assert!(
        state.building(expansion).is_none(),
        "sustained artillery destroys the support Foundry"
    );
    assert!(
        state.building(extractor).is_some(),
        "the Extractor survives"
    );
    assert_eq!(state_income(&state, extractor), ExtractorSupport::Remote);
}

#[test]
fn the_contest_cycle_re_derelicts_and_rebuilds() {
    let mut scenario = arena(
        1_000,
        vec![
            harvester(1, 12, 4),
            UnitSpec {
                player: 1,
                kind: UnitKind::Sentinel,
                x: 12,
                y: 5,
            },
        ],
        vec![],
    );
    scenario.buildings.push(common::building(
        0,
        BuildingKind::Extractor,
        FRAME.x,
        FRAME.y,
    ));
    let mut state = scenario.build().unwrap();
    let machine = building_id(&state, |b| b.kind == BuildingKind::Extractor);
    let (rebuilder, raider) = (state.units()[0].id, state.units()[1].id);

    // The raider grinds the restored machine down.
    state.tick(&[cmd(
        1,
        orders::attack([raider], aftermine_sim::Target::Building(machine)),
    )]);
    let mut fell = false;
    for _ in 0..4_000 {
        let report = state.tick(&[]);
        if report
            .events
            .iter()
            .any(|e| matches!(e, Event::BuildingDestroyed { building, .. } if *building == machine))
        {
            fell = true;
            break;
        }
    }
    assert!(fell, "the machine falls to sustained fire");
    assert!(
        state.map().is_extractor_frame(FRAME),
        "the frame outlives the machine"
    );

    // The other side rebuilds on the same frame and owns the yield.
    state.tick(&[build(1, rebuilder, BuildingKind::Extractor, FRAME)]);
    assert!(
        state
            .buildings()
            .iter()
            .any(|b| b.kind == BuildingKind::Extractor
                && b.anchor == FRAME
                && b.player == PlayerId(1)),
        "the ground changes hands"
    );
}

fn crucible() -> BuildingSpec {
    building(0, BuildingKind::Crucible, TilePos::new(30, 10))
}

fn deep_bore(state: &State) -> State {
    let mut value = serde_json::to_value(state).unwrap();
    let extractor = extractor_id(state);
    for building in value["buildings"].as_array_mut().unwrap() {
        if building["id"] == serde_json::json!(extractor) {
            building["tier"] = serde_json::json!(1);
        }
    }
    serde_json::from_value(value).unwrap()
}

/// Why seat zero's Deep Bore upgrade was refused, if it was. A refusal
/// leaves the world exactly as an idle tick would.
fn refusal(scenario: &Scenario) -> Option<RejectReason> {
    let mut state = scenario.build().unwrap();
    let extractor = extractor_id(&state);
    let mut idle = state.clone();
    idle.tick(&[]);
    let report = state.tick(&[cmd(
        0,
        Command::UpgradeBuilding {
            building: extractor,
        },
    )]);
    let reason = report.events.iter().find_map(|event| match event {
        Event::CommandRejected { reason, .. } => Some(*reason),
        _ => None,
    });
    if reason.is_some() {
        assert_eq!(
            state.hash(),
            idle.hash(),
            "a refused upgrade changes nothing"
        );
    }
    reason
}

#[test]
fn a_deep_bore_needs_a_crucible_and_a_foundry_in_reach_when_it_starts() {
    let support = building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY);
    assert_eq!(
        refusal(&support_arena(350, vec![], vec![support, crucible()])),
        None,
        "footprints exactly eight apart support the upgrade"
    );
    assert_eq!(
        refusal(&support_arena(
            350,
            vec![],
            vec![
                building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY.offset(-1, 0)),
                crucible(),
            ],
        )),
        Some(RejectReason::MissingFoundrySupport),
        "nine tiles is out of reach"
    );
    assert_eq!(
        refusal(&support_arena(
            350,
            vec![],
            vec![
                building(1, BuildingKind::Foundry, SUPPORT_FOUNDRY),
                crucible()
            ],
        )),
        Some(RejectReason::MissingFoundrySupport),
        "an enemy Foundry supports nothing of ours"
    );
    assert_eq!(
        refusal(&support_arena(350, vec![], vec![])),
        Some(RejectReason::MissingPrerequisite),
        "the Crucible is checked before the Foundry"
    );
    assert_eq!(
        refusal(&support_arena(349, vec![], vec![support, crucible()])),
        Some(RejectReason::NotEnoughScrap)
    );
}

#[test]
fn a_supported_extractor_refits_offline_into_a_deep_bore() {
    let mut state = support_arena(
        350,
        vec![],
        vec![
            building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY),
            crucible(),
        ],
    )
    .build()
    .unwrap();
    let extractor = extractor_id(&state);
    let refit = BuildingKind::Extractor
        .upgrade_from(0)
        .expect("the Extractor has a Deep Bore rung");
    assert_eq!((refit.cost, refit.build_ticks), (350, 600));

    state.tick(&[cmd(
        0,
        Command::UpgradeBuilding {
            building: extractor,
        },
    )]);
    for _ in 2..refit.build_ticks {
        assert!(!state.building(extractor).unwrap().built());
        assert_eq!(state.extractor_income(extractor), None);
        assert_eq!(
            state.player(PlayerId(0)).scrap,
            0,
            "the refit earns nothing"
        );
        state.tick(&[]);
    }
    state.tick(&[]);

    let bore = state.building(extractor).unwrap();
    assert!(bore.built());
    assert_eq!(bore.kind.tier_name(bore.tier), "deep bore");
    assert_eq!(bore.hp, 900);
    let income = state.extractor_income(extractor).unwrap();
    assert_eq!(
        (income.tier(), income.support()),
        (1, ExtractorSupport::Supported)
    );
}

#[test]
fn a_deep_bore_triples_the_yield_and_support_still_does_not_stack() {
    let remote = deep_bore(&support_arena(0, vec![], vec![]).build().unwrap());
    let supported = deep_bore(
        &support_arena(
            0,
            vec![],
            vec![building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY)],
        )
        .build()
        .unwrap(),
    );
    let twice_supported = deep_bore(
        &support_arena(
            0,
            vec![],
            vec![
                building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY),
                building(0, BuildingKind::Foundry, TilePos::new(20, 14)),
            ],
        )
        .build()
        .unwrap(),
    );
    let per_minute = |state: &State| {
        state
            .extractor_income(extractor_id(state))
            .unwrap()
            .scrap_per_minute()
    };
    assert_eq!(per_minute(&remote), 360);
    assert_eq!(per_minute(&supported), 540);
    assert_eq!(earnings_over(remote, 0, 20), 6);
    assert_eq!(earnings_over(supported, 0, 20), 9);
    assert_eq!(
        earnings_over(twice_supported, 0, 20),
        9,
        "a second Foundry adds nothing"
    );
}

const BASTION: TilePos = TilePos { x: 20, y: 14 };

/// Seat one's Bastion within range of the support frame but beyond its own
/// sight, and seat zero's Extractor ready to refit.
fn public_arena() -> Scenario {
    support_arena(
        350,
        vec![],
        vec![
            building(0, BuildingKind::Foundry, SUPPORT_FOUNDRY),
            crucible(),
            building(1, BuildingKind::Bastion, BASTION),
        ],
    )
}

fn bore_target() -> aftermine_sim::RememberedBuilding {
    aftermine_sim::RememberedBuilding {
        owner: PlayerId(0),
        building_kind: BuildingKind::Extractor,
        anchor: SUPPORT_FRAME,
    }
}

fn focus_on_the_bore(state: &mut State) -> aftermine_sim::TickReport {
    let bastion = building_id(state, |building| building.kind == BuildingKind::Bastion);
    state.tick(&[cmd(
        1,
        orders::focus_fire(
            [bastion],
            aftermine_sim::AttackTarget::RememberedBuilding(bore_target()),
        ),
    )])
}

#[test]
fn every_seat_knows_a_deep_bore_from_the_moment_its_refit_starts() {
    let mut state = public_arena().build().unwrap();
    let extractor = extractor_id(&state);
    let unseen = |state: &State| {
        (0..2).all(|dy| {
            (0..2).all(|dx| {
                !state
                    .vision(PlayerId(1))
                    .visible(SUPPORT_FRAME.offset(dx, dy))
            })
        })
    };
    assert!(unseen(&state), "premise: seat one cannot see the frame");
    assert!(
        aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(1))
            .public_buildings
            .is_empty()
    );
    let refused = focus_on_the_bore(&mut state);
    assert!(
        refused
            .events
            .iter()
            .any(|event| matches!(event, Event::CommandRejected { .. })),
        "an unseen, unremembered Extractor is no target"
    );

    state.tick(&[cmd(
        0,
        Command::UpgradeBuilding {
            building: extractor,
        },
    )]);
    assert!(unseen(&state));
    let known = aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(1));
    assert_eq!(
        known.public_buildings,
        vec![aftermine_sim::PublicBuilding {
            owner: PlayerId(0),
            kind: BuildingKind::Extractor,
            tier: 1,
            anchor: SUPPORT_FRAME,
            progress: None,
        }],
        "known mid-refit, with no sight"
    );
    assert!(
        aftermine_sim::observation::ObservationData::fog_honest(&state, PlayerId(0))
            .public_buildings
            .is_empty(),
        "a seat's own Deep Bore is already a full row"
    );
    assert!(state.extractor_frame_claim_known(PlayerId(1), SUPPORT_FRAME));
    let accepted = focus_on_the_bore(&mut state);
    assert!(
        !accepted
            .events
            .iter()
            .any(|event| matches!(event, Event::CommandRejected { .. })),
        "a public Deep Bore is a target without a ghost"
    );
}

#[test]
fn a_cancelled_refit_is_forgotten_like_a_fallen_one_and_mines_again() {
    // Seat 1 remembers the Extractor from before its refit, out of sight.
    let built = public_arena().build().unwrap();
    let extractor = extractor_id(&built);
    let mut value = serde_json::to_value(&built).unwrap();
    value["vision"][1]["ghosts"] = serde_json::json!([aftermine_sim::GhostBuilding {
        kind: BuildingKind::Extractor,
        owner: PlayerId(0),
        anchor: SUPPORT_FRAME,
        hp: 600,
        built: true,
        tier: 0,
    }]);
    let mut state: State = serde_json::from_value(value).unwrap();
    state.validate_invariants().unwrap();
    let remembered = |state: &State| {
        state
            .vision(PlayerId(1))
            .ghosts()
            .iter()
            .any(|ghost| ghost.anchor == SUPPORT_FRAME)
    };
    let public = |state: &State| {
        aftermine_sim::observation::ObservationData::fog_honest(state, PlayerId(1))
            .public_buildings
            .len()
    };
    state.tick(&[cmd(
        0,
        Command::UpgradeBuilding {
            building: extractor,
        },
    )]);
    assert_eq!(public(&state), 1, "premise: the refit is public");
    assert!(remembered(&state), "premise: the ghost outlives the refit");
    assert_eq!(state.extractor_income(extractor), None, "premise: offline");

    state.tick(&[cmd(
        0,
        Command::Cancel {
            building: extractor,
        },
    )]);
    assert_eq!(public(&state), 0, "an Extractor is not public");
    assert!(
        !remembered(&state),
        "the Deep Bore leaves every seat's knowledge as if it had fallen"
    );
    assert!(
        state.extractor_income(extractor).is_some(),
        "the Extractor mines again at once"
    );
    state.validate_invariants().unwrap();
}

#[test]
fn a_fallen_deep_bore_is_forgotten_everywhere_but_an_extractor_ghost_stays() {
    for tier in [0u8, 1] {
        let built = public_arena().build().unwrap();
        let mut value = serde_json::to_value(&built).unwrap();
        let extractor = extractor_id(&built);
        for building in value["buildings"].as_array_mut().unwrap() {
            if building["id"] == serde_json::json!(extractor) {
                building["tier"] = serde_json::json!(tier);
            }
        }
        let ghost = aftermine_sim::GhostBuilding {
            kind: BuildingKind::Extractor,
            owner: PlayerId(0),
            anchor: SUPPORT_FRAME,
            hp: 600,
            built: true,
            tier: 0,
        };
        value["vision"][1]["ghosts"] = serde_json::json!([ghost]);
        let mut state: State = serde_json::from_value(value).unwrap();
        state.validate_invariants().unwrap();

        let report = focus_on_the_bore(&mut state);
        assert!(
            !report
                .events
                .iter()
                .any(|event| matches!(event, Event::CommandRejected { .. })),
            "tier {tier}: the ghost makes it a target"
        );
        let mut blind = false;
        for _ in 0..3_000 {
            if state.building(extractor).is_none() {
                break;
            }
            let report = state.tick(&[]);
            blind |= report.events.iter().any(|event| {
                matches!(
                    event,
                    Event::ShellLaunched {
                        target: None,
                        player: PlayerId(1),
                        ..
                    }
                )
            });
        }
        assert!(blind, "tier {tier}: the Bastion fires without sight");
        assert!(
            state.building(extractor).is_none(),
            "tier {tier}: premise: the Bastion levels it"
        );
        let remembered = state
            .vision(PlayerId(1))
            .ghosts()
            .iter()
            .any(|ghost| ghost.anchor == SUPPORT_FRAME);
        assert_eq!(remembered, tier == 0, "tier {tier}");
        assert_eq!(
            state
                .attack_objective(
                    PlayerId(1),
                    aftermine_sim::AttackTarget::RememberedBuilding(bore_target())
                )
                .is_some(),
            tier == 0,
            "tier {tier}"
        );
        state.validate_invariants().unwrap();
    }
}
