use super::*;
use crate::defenses;
use crate::investments::{ADOPT, Investment};
use crate::memory::Memory;
use crate::profile::PersonalityTraits;
use aftermine_sim::observation::ObservationData;

/// West's Foundry anchor in the arena.
const FOUNDRY: TilePos = TilePos::new(3, 5);

/// The arena with both seats' harvesting saturated.
fn settled(scrap: u32) -> Scenario {
    let mut scenario = arena(scrap);
    scenario.units.extend(workforce(0));
    scenario.units.extend(workforce(1));
    scenario.units.extend(standing_army(0));
    scenario.units.extend(standing_army(1));
    scenario
}

/// [`settled`] with West's Fabricator standing behind its Foundry, where the
/// base's edge stays put, so West may build Bastions.
fn fabricated(scrap: u32) -> Scenario {
    let mut scenario = settled(scrap);
    scenario
        .buildings
        .push(building(0, BuildingKind::Fabricator, 3, 8));
    scenario
}

fn traits(fortification: u8) -> PersonalityTraits {
    PersonalityTraits {
        fortification,
        ..middling()
    }
}

/// West's defense and defense-upgrade investments in `state`, with too
/// small an army to hold on its own.
fn wanted(
    scenario: &Scenario,
    state: &State,
    memory: &Memory,
    fortification: u8,
) -> Vec<(Investment, u32)> {
    wanted_by(0, true, scenario, state, memory, fortification)
}

/// A seat's defense and defense-upgrade investments in `state`.
fn wanted_by(
    player: u8,
    exposed: bool,
    scenario: &Scenario,
    state: &State,
    memory: &Memory,
    fortification: u8,
) -> Vec<(Investment, u32)> {
    wanted_at(
        player,
        exposed,
        scenario,
        state,
        memory,
        fortification,
        stakes(),
    )
}

/// A seat's defense and defense-upgrade investments in `state` against
/// `stakes`.
fn wanted_at(
    player: u8,
    exposed: bool,
    scenario: &Scenario,
    state: &State,
    memory: &Memory,
    fortification: u8,
    stakes: defenses::Stakes,
) -> Vec<(Investment, u32)> {
    let observation = ObservationData::fog_honest(state, PlayerId(player));
    let model = map(scenario);
    defenses::investments(
        &observation,
        &model,
        memory,
        traits(fortification),
        true,
        exposed,
        stakes,
    )
}

/// Where a defense of `kind` is wanted, and its score.
fn offer(wanted: &[(Investment, u32)], kind: BuildingKind) -> Option<(TilePos, u32)> {
    wanted
        .iter()
        .find_map(|(investment, score)| match investment {
            Investment::Defense {
                kind: offered,
                anchor,
            } if *offered == kind => Some((*anchor, *score)),
            _ => None,
        })
}

/// Whether a 1x1 site stands off the West Foundry on the side facing the
/// East start, a gap of two or three tiles away.
fn guards_the_east_side(anchor: TilePos) -> bool {
    let gap = crate::frame::gap(FOUNDRY, (2, 2), anchor, (1, 1));
    anchor.x > FOUNDRY.x + 1 && (2..=3).contains(&gap)
}

#[test]
fn a_fortified_seat_guards_its_foundry_toward_the_enemy_and_a_thrifty_one_does_not() {
    let scenario = settled(400);
    let state = scenario.build().unwrap();
    let commands = seat_with(&scenario, 0, fortified()).act(&state, &mut OwnEvents::default());
    let [(BuildingKind::Turret, anchor)] = builds(&commands)[..] else {
        panic!("{commands:?}");
    };
    assert!(guards_the_east_side(anchor), "{anchor:?}");

    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands)
            .iter()
            .all(|(kind, _)| *kind != BuildingKind::Turret),
        "{commands:?}"
    );
}

/// The fabricated arena with an Array watching West's way in, so a Bastion fires
/// as far as it reaches, and a known East army of `enemy` at `tiles` and
/// East's `others`.
fn watched(enemy: UnitKind, tiles: &[(i32, i32)], others: &[(UnitKind, i32, i32)]) -> Scenario {
    let mut scenario = fabricated(0);
    // Room for the guns along the standing army's row, and only `enemy` known.
    scenario
        .units
        .retain(|unit| unit.kind != UnitKind::Sentinel);
    scenario
        .buildings
        .push(building(0, BuildingKind::Array, 9, 3));
    scenario.units.push(unit(0, UnitKind::Kestrel, 10, 5));
    for (x, y) in tiles {
        scenario.units.push(unit(1, enemy, *x, *y));
    }
    for (kind, x, y) in others {
        scenario.units.push(unit(1, *kind, *x, *y));
    }
    scenario
}

/// West's defense offers on `scenario`, with what West sees remembered.
fn offers(scenario: &Scenario) -> Vec<(Investment, u32)> {
    let state = scenario.build().unwrap();
    let mut memory = Memory::default();
    memory.observe(&ObservationData::fog_honest(&state, PlayerId(0)));
    wanted(scenario, &state, &memory, 85)
}

/// The Turrets and Bastions West lays one after another, best first, on
/// [`watched`].
fn guns_laid(enemy: UnitKind, tiles: &[(i32, i32)]) -> Vec<BuildingKind> {
    let mut scenario = watched(enemy, tiles, &[]);
    let mut laid = Vec::new();
    for _ in 0..6 {
        let offered = offers(&scenario);
        let Some((kind, anchor)) = [BuildingKind::Turret, BuildingKind::Bastion]
            .into_iter()
            .filter_map(|kind| offer(&offered, kind).map(|(anchor, score)| (score, kind, anchor)))
            .max_by_key(|(score, _, _)| *score)
            .map(|(_, kind, anchor)| (kind, anchor))
        else {
            break;
        };
        laid.push(kind);
        scenario
            .buildings
            .push(building(0, kind, anchor.x, anchor.y));
    }
    laid
}

const SPREAD: [(i32, i32); 6] = [(13, 1), (13, 5), (13, 9), (17, 1), (17, 5), (17, 9)];
const CLUMPED: [(i32, i32); 6] = [(13, 4), (13, 5), (13, 6), (14, 4), (14, 5), (14, 6)];

#[test]
fn turrets_and_bastions_share_a_watched_approach_by_what_they_hold_per_scrap() {
    // Wardens beat a Turret and lose to a Bastion, so a Bastion leads against
    // a known army of them; once Bastions hold most of it, a cheaper Turret
    // closes what is left.
    let laid = guns_laid(UnitKind::Warden, &SPREAD);
    assert_eq!(laid.first(), Some(&BuildingKind::Bastion), "{laid:?}");
    assert!(laid.contains(&BuildingKind::Turret), "{laid:?}");
}

#[test]
fn a_bastion_outscores_a_turret_against_wardens_but_not_against_sentinels() {
    // A Turret reaches Wardens as well as Sentinels, but Wardens beat it and
    // lose to a Bastion. Against Sentinels worth as much, which a Turret
    // beats too, the cheaper Turret is worth at least as much per scrap.
    let scores = |enemy: UnitKind, count: usize| {
        let offered = offers(&watched(enemy, &SPREAD[..count], &[]));
        let score = |kind| offer(&offered, kind).map_or(0, |(_, score)| score);
        (score(BuildingKind::Bastion), score(BuildingKind::Turret))
    };
    assert!(
        6 * UnitKind::Sentinel.stats().cost <= 2 * UnitKind::Warden.stats().cost,
        "premise: the Sentinels are worth no more than the Wardens"
    );
    let (bastion, turret) = scores(UnitKind::Warden, 2);
    assert!(bastion > turret, "{bastion} against {turret}");
    let (bastion, turret) = scores(UnitKind::Sentinel, 6);
    assert!(turret >= bastion, "{turret} against {bastion}");
}

#[test]
fn a_clump_in_the_air_does_not_count_against_spread_ground_attackers() {
    let spread = [(12, 1), (15, 1), (18, 1), (12, 9), (15, 9), (18, 9)];
    let buzzards = [
        (UnitKind::Buzzard, 14, 6),
        (UnitKind::Buzzard, 15, 6),
        (UnitKind::Buzzard, 14, 7),
        (UnitKind::Buzzard, 15, 7),
    ];
    let bastion = |others: &[(UnitKind, i32, i32)]| {
        offer(
            &offers(&watched(UnitKind::Warden, &spread, others)),
            BuildingKind::Bastion,
        )
    };
    assert!(bastion(&[]).is_some(), "premise: a Bastion is offered");
    assert_eq!(bastion(&buzzards), bastion(&[]));
}

#[test]
fn a_gun_an_army_outranges_is_not_built_against_it() {
    for tiles in [SPREAD, CLUMPED] {
        let laid = guns_laid(UnitKind::Lancer, &tiles);
        assert_eq!(laid.first(), Some(&BuildingKind::Bastion), "{laid:?}");
        assert!(
            !laid.contains(&BuildingKind::Turret),
            "Lancers outrange a Turret: {laid:?}"
        );
    }
}

#[test]
fn a_known_army_draws_more_guns_than_a_lone_enemy() {
    let second = |army: &[(i32, i32)]| {
        let mut scenario = settled(0);
        let first = offer(
            &wanted(
                &scenario,
                &scenario.build().unwrap(),
                &Memory::default(),
                85,
            ),
            BuildingKind::Turret,
        )
        .expect("a first Turret is wanted")
        .0;
        scenario
            .buildings
            .push(building(0, BuildingKind::Turret, first.x, first.y));
        scenario.units.push(unit(0, UnitKind::Kestrel, 10, 5));
        // Sentinels, which a Turret beats, so Turrets are what holds them.
        for (x, y) in army {
            scenario.units.push(unit(1, UnitKind::Sentinel, *x, *y));
        }
        let state = scenario.build().unwrap();
        let mut memory = Memory::default();
        memory.observe(&ObservationData::fog_honest(&state, PlayerId(0)));
        offer(
            &wanted(&scenario, &state, &memory, 85),
            BuildingKind::Turret,
        )
        .map_or(0, |(_, score)| score)
    };
    let lone = second(&[(13, 5)]);
    let army = second(&[
        (13, 4),
        (13, 5),
        (13, 6),
        (14, 4),
        (14, 5),
        (14, 6),
        (15, 4),
        (15, 6),
    ]);
    assert!(army > lone, "{army} against {lone}");
}

#[test]
fn a_quiet_approach_draws_more_guns_the_larger_the_stance_minimum() {
    let guns = |minimum: u64| {
        let stakes = defenses::Stakes { minimum };
        let mut scenario = settled(0);
        for count in 0..16 {
            let state = scenario.build().unwrap();
            let offered = wanted_at(0, true, &scenario, &state, &Memory::default(), 85, stakes);
            let Some((anchor, _)) = offer(&offered, BuildingKind::Turret) else {
                return count;
            };
            scenario
                .buildings
                .push(building(0, BuildingKind::Turret, anchor.x, anchor.y));
        }
        panic!("the guns never hold the stance minimum off");
    };
    let minimum = stakes().minimum;
    let (small, large) = (guns(minimum / 2), guns(minimum * 2));
    assert!(small > 0, "premise");
    assert!(large > small, "{large} against {small}");
}

#[test]
fn flak_waits_for_air_evidence() {
    let flak = |wanted: &[(Investment, u32)]| {
        wanted.iter().any(|(investment, _)| {
            matches!(
                investment,
                Investment::Defense {
                    kind: BuildingKind::FlakTurret,
                    ..
                }
            )
        })
    };
    let mut scenario = settled(0);
    let state = scenario.build().unwrap();
    assert!(!flak(&wanted(&scenario, &state, &Memory::default(), 85)));

    scenario.units.push(unit(1, UnitKind::Buzzard, 10, 5));
    let state = scenario.build().unwrap();
    assert!(flak(&wanted(&scenario, &state, &Memory::default(), 85)));
}

#[test]
fn ground_defenses_face_only_enemies_that_can_walk_in() {
    let ground_when = |exposed: bool, scenario: &Scenario| {
        let state = scenario.build().unwrap();
        wanted_by(0, exposed, scenario, &state, &Memory::default(), 85)
            .iter()
            .any(|(investment, _)| {
                matches!(
                    investment,
                    Investment::Defense {
                        kind: BuildingKind::Turret | BuildingKind::Bastion,
                        ..
                    }
                )
            })
    };
    let ground = |scenario: &Scenario| ground_when(false, scenario);
    let mut scenario = settled(0);
    for row in &mut scenario.map[1..11] {
        row.replace_range(11..13, "##");
    }
    assert!(
        !ground(&scenario),
        "the hostile start is across a chasm from every asset"
    );
    assert!(
        ground_when(true, &scenario),
        "with no army to meet a landing, the seat guards against one"
    );
    scenario.units.push(unit(1, UnitKind::Sentinel, 14, 5));
    assert!(
        !ground(&scenario),
        "a raider in sight across the chasm cannot walk in"
    );
    scenario.units.push(unit(1, UnitKind::Sentinel, 9, 5));
    assert!(
        ground(&scenario),
        "a raider on the seat's own ground counts"
    );
}

#[test]
fn a_building_is_guarded_only_where_a_harvester_can_build() {
    let far_side = |scenario: &Scenario| {
        let state = scenario.build().unwrap();
        wanted_by(0, false, scenario, &state, &Memory::default(), 85)
            .iter()
            .any(|(investment, _)| {
                matches!(investment, Investment::Defense { anchor, .. } if anchor.x > 12)
            })
    };
    let mut scenario = settled(0);
    for row in &mut scenario.map[1..11] {
        row.replace_range(11..13, "##");
    }
    scenario
        .buildings
        .push(building(0, BuildingKind::Foundry, 14, 8));
    assert!(
        !far_side(&scenario),
        "no Harvester stands on the Foundry's island"
    );
    scenario.units.push(harvester(0, 14, 7));
    assert!(far_side(&scenario));
}

#[test]
fn a_refused_site_is_not_chosen_again() {
    let scenario = settled(0);
    let state = scenario.build().unwrap();
    let turret = |memory: &Memory| {
        wanted(&scenario, &state, memory, 85)
            .into_iter()
            .find_map(|(investment, _)| match investment {
                Investment::Defense {
                    kind: BuildingKind::Turret,
                    anchor,
                } => Some(anchor),
                _ => None,
            })
            .unwrap()
    };
    let mut memory = Memory::default();
    let first = turret(&memory);
    memory.fail(BuildingKind::Turret, first, 0);
    let second = turret(&memory);
    assert_ne!(first, second);
    assert!(guards_the_east_side(second), "{second:?}");
}

#[test]
fn an_emergency_turret_faces_raiders_only_while_the_approach_is_bare() {
    let raided = |defended: bool| {
        let mut scenario = arena(200);
        scenario.units.push(unit(1, UnitKind::Sentinel, 9, 5));
        if defended {
            scenario
                .buildings
                .push(building(0, BuildingKind::Turret, 7, 5));
        }
        let state = scenario.build().unwrap();
        seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default())
    };
    let commands = raided(false);
    let [(BuildingKind::Turret, anchor)] = builds(&commands)[..] else {
        panic!("{commands:?}");
    };
    assert!(guards_the_east_side(anchor), "{anchor:?}");
    assert!(
        trains(&commands)
            .iter()
            .all(|(_, kind)| *kind != UnitKind::Harvester),
        "scrap goes to the fight, not the economy: {commands:?}"
    );
    assert!(
        builds(&raided(true)).is_empty(),
        "a covered approach needs no emergency"
    );
}

#[test]
fn an_emergency_turret_guards_the_building_under_attack() {
    let expansion = TilePos::new(14, 8);
    let mut scenario = arena(200);
    scenario
        .buildings
        .push(building(0, BuildingKind::Foundry, expansion.x, expansion.y));
    scenario.units.push(unit(1, UnitKind::Sentinel, 18, 10));
    let state = scenario.build().unwrap();
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    let [(BuildingKind::Turret, anchor)] = builds(&commands)[..] else {
        panic!("{commands:?}");
    };
    assert!(
        crate::frame::gap(expansion, (2, 2), anchor, (1, 1)) <= 3,
        "beside the raided Foundry, not the home one: {anchor:?}"
    );
}

#[test]
fn an_air_raid_gets_its_emergency_flak_when_a_turret_is_out_of_reach() {
    // The raid's Sentinel stands beside the expansion; West's own Sentinels
    // there hold it, so a Flak Turret, which cannot fire on it, is not raised
    // only to be torn down.
    let expansion = TilePos::new(14, 8);
    let mut scenario = arena(95);
    scenario
        .buildings
        .push(building(0, BuildingKind::Foundry, expansion.x, expansion.y));
    scenario.units.extend([
        unit(1, UnitKind::Sentinel, 16, 10),
        unit(1, UnitKind::Buzzard, 16, 9),
        unit(0, UnitKind::Sentinel, 13, 10),
        unit(0, UnitKind::Sentinel, 14, 10),
    ]);
    let state = scenario.build().unwrap();
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands)
            .iter()
            .any(|(kind, _)| *kind == BuildingKind::FlakTurret),
        "a Flak Turret, though no Turret is affordable: {commands:?}"
    );
}

#[test]
fn each_pressed_building_gets_its_own_emergency_turret() {
    let expansion = TilePos::new(14, 8);
    let mut scenario = arena(400);
    scenario
        .buildings
        .push(building(0, BuildingKind::Foundry, expansion.x, expansion.y));
    scenario.units.extend([
        unit(1, UnitKind::Sentinel, 18, 10),
        unit(1, UnitKind::Sentinel, 6, 5),
    ]);
    let state = scenario.build().unwrap();
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    let turrets: Vec<TilePos> = builds(&commands)
        .into_iter()
        .filter(|(kind, _)| *kind == BuildingKind::Turret)
        .map(|(_, anchor)| anchor)
        .collect();
    for foundry in [FOUNDRY, expansion] {
        assert!(
            turrets
                .iter()
                .any(|anchor| crate::frame::gap(foundry, (2, 2), *anchor, (1, 1)) <= 3),
            "a Turret beside {foundry:?}: {commands:?}"
        );
    }
}

#[test]
fn the_least_valuable_of_many_buildings_is_guarded_too() {
    let reclaimer = TilePos::new(21, 10);
    let mut scenario = arena(200);
    scenario.buildings.extend(
        [(1, 1), (4, 1), (7, 1), (1, 8), (4, 8)]
            .into_iter()
            .map(|(x, y)| building(0, BuildingKind::Fabricator, x, y)),
    );
    scenario.buildings.push(building(
        0,
        BuildingKind::Reclaimer,
        reclaimer.x,
        reclaimer.y,
    ));
    scenario.units.push(unit(1, UnitKind::Scuttler, 22, 7));
    let state = scenario.build().unwrap();
    // The raider at the least valuable building is answered too: an
    // emergency Turret beside it, or units that beat a Scuttler.
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    let turret = builds(&commands).iter().any(|(kind, anchor)| {
        *kind == BuildingKind::Turret && crate::frame::gap(reclaimer, (1, 1), *anchor, (1, 1)) <= 3
    });
    let beaters = trains(&commands)
        .iter()
        .any(|(_, kind)| crate::counters::pair(*kind, UnitKind::Scuttler) > 1_000);
    assert!(turret || beaters, "{commands:?}");
}

#[test]
fn mirrored_seats_face_mirrored_threats_that_tie() {
    let mut scenario = settled(400);
    for player in &mut scenario.players {
        player.bot_config = Some(fortified());
    }
    scenario.units.extend([
        unit(1, UnitKind::Sentinel, 8, 3),
        unit(1, UnitKind::Sentinel, 8, 8),
        unit(0, UnitKind::Sentinel, 15, 8),
        unit(0, UnitKind::Sentinel, 15, 3),
    ]);
    let state = scenario.build().unwrap();
    let west = seat_with(&scenario, 0, fortified()).act(&state, &mut OwnEvents::default());
    let east = seat_with(&scenario, 1, fortified()).act(&state, &mut OwnEvents::default());
    assert!(!builds(&west).is_empty(), "premise: {west:?}");
    assert_eq!(mirror(&state, west), east);
}

#[test]
fn a_defense_upgrades_only_with_its_prerequisite_and_no_threat_near() {
    let staged = |fabricator: bool, raider: Option<(UnitKind, i32)>| {
        let mut scenario = settled(0);
        // Only the staged raider threatens the Turret.
        scenario
            .units
            .retain(|unit| unit.player == 0 || unit.kind != UnitKind::Sentinel);
        scenario
            .buildings
            .push(building(0, BuildingKind::Turret, 7, 5));
        if fabricator {
            scenario
                .buildings
                .push(building(0, BuildingKind::Fabricator, 3, 1));
        }
        if let Some((kind, x)) = raider {
            scenario
                .units
                .extend([unit(1, kind, x, 5), unit(0, UnitKind::Kestrel, x - 1, 6)]);
        }
        let state = scenario.build().unwrap();
        let turret = state
            .buildings()
            .iter()
            .find(|building| building.kind == BuildingKind::Turret)
            .unwrap()
            .id;
        // A presumed army larger than the Turret holds, so a heavier one
        // has something to add.
        let stakes = defenses::Stakes {
            minimum: 4 * crate::missions::minimum(BotStance::Turtle),
        };
        wanted_at(0, true, &scenario, &state, &Memory::default(), 60, stakes)
            .iter()
            .any(|(investment, _)| {
                *investment
                    == Investment::Upgrade {
                        building: turret,
                        tier: 1,
                    }
            })
    };
    assert!(staged(true, None));
    assert!(!staged(false, None), "a Heavy Turret needs a Fabricator");
    assert!(
        !staged(true, Some((UnitKind::Sentinel, 11))),
        "an upgrade under fire would be caught down"
    );
    assert!(
        staged(true, Some((UnitKind::Sentinel, 16))),
        "premise: a Sentinel that far cannot reach it"
    );
    assert!(
        !staged(true, Some((UnitKind::Bombard, 16))),
        "a Bombard that far still can"
    );
}

#[test]
fn mirrored_seats_fortify_mirrored_spots() {
    let mut scenario = settled(400);
    for player in &mut scenario.players {
        player.bot_config = Some(fortified());
    }
    let state = scenario.build().unwrap();
    let west = seat_with(&scenario, 0, fortified()).act(&state, &mut OwnEvents::default());
    let east = seat_with(&scenario, 1, fortified()).act(&state, &mut OwnEvents::default());
    assert!(!builds(&west).is_empty(), "premise: {west:?}");
    assert_eq!(mirror(&state, west), east);
}

#[test]
fn checkpoints_reject_a_defense_off_the_map() {
    let scenario = settled(0);
    let state = scenario.build().unwrap();
    let json = serde_json::to_value(seat(&scenario, 0).checkpoint()).unwrap();
    let restore = |target: serde_json::Value| {
        let mut json = json.clone();
        json["saving"] = serde_json::json!({"protected": 0, "target": target});
        let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
        Opponent::restore(&checkpoint, &scenario, &state, map(&scenario))
    };
    let defense = |x: i32| {
        serde_json::json!({
            "investment": {"defense": {"kind": "turret", "anchor": {"x": x, "y": 5}}},
            "attempt": null,
        })
    };
    assert!(restore(defense(8)).is_ok());
    assert_eq!(
        restore(defense(99)).err().unwrap(),
        "checkpoint saving target is off the map"
    );
}

#[test]
fn an_array_watches_the_way_in_and_lets_a_bastion_fire_further() {
    let mut scenario = fabricated(0);
    let state = scenario.build().unwrap();
    let bare = wanted(&scenario, &state, &Memory::default(), 85);
    let (array, _) = offer(&bare, BuildingKind::Array).expect("an Array is wanted");
    let bastion = offer(&bare, BuildingKind::Bastion).map_or(0, |(_, score)| score);

    // A Harvester standing on the site steps aside for it.
    scenario
        .units
        .retain(|unit| (unit.x, unit.y) != (array.x, array.y));
    scenario
        .buildings
        .push(building(0, BuildingKind::Array, array.x, array.y));
    let state = scenario.build().unwrap();
    let watched = wanted(&scenario, &state, &Memory::default(), 85);
    assert!(
        offer(&watched, BuildingKind::Array).is_none(),
        "a second Array would watch nothing new: {watched:?}"
    );
    assert!(
        offer(&watched, BuildingKind::Bastion).is_some_and(|(_, score)| score > bastion),
        "radar spots for the Bastion: {bare:?} then {watched:?}"
    );
}

#[test]
fn an_array_going_up_already_watches_the_way_in_but_spots_for_nothing_yet() {
    let mut scenario = fabricated(90);
    let state = scenario.build().unwrap();
    let bare = wanted(&scenario, &state, &Memory::default(), 85);
    let (array, _) = offer(&bare, BuildingKind::Array).expect("an Array is wanted");

    // A Harvester standing on the site steps aside for it.
    scenario
        .units
        .retain(|unit| (unit.x, unit.y) != (array.x, array.y));
    let mut going_up = scenario.build().unwrap();
    let builder = at(&going_up, 2, 6);
    going_up.tick(&[PlayerCommand {
        player: PlayerId(0),
        command: Command::Build {
            units: vec![builder],
            kind: BuildingKind::Array,
            anchor: array,
            queue: false,
            defer: false,
        },
    }]);
    assert!(
        going_up.buildings().iter().any(|building| {
            building.kind == BuildingKind::Array
                && building.anchor == array
                && building.under_construction()
                && !building.provisional()
        }),
        "premise: the Array is a site"
    );
    let unfinished = wanted(&scenario, &going_up, &Memory::default(), 85);
    assert!(
        offer(&unfinished, BuildingKind::Array).is_none(),
        "an Array going up already watches the way in: {unfinished:?}"
    );

    scenario
        .buildings
        .push(building(0, BuildingKind::Array, array.x, array.y));
    let built = scenario.build().unwrap();
    let watched = wanted(&scenario, &built, &Memory::default(), 85);
    let bastion = |wanted: &[(Investment, u32)]| {
        offer(wanted, BuildingKind::Bastion).map_or(0, |(_, score)| score)
    };
    assert!(
        bastion(&unfinished) < bastion(&watched),
        "only a built Array spots for the Bastion: {unfinished:?} then {watched:?}"
    );
}

#[test]
fn an_array_watches_for_aircraft_where_no_ground_threat_is_known() {
    let mut scenario = settled(0);
    for row in &mut scenario.map[1..11] {
        row.replace_range(11..13, "##");
    }
    scenario.units.extend([
        unit(1, UnitKind::Buzzard, 21, 3),
        unit(0, UnitKind::Kestrel, 20, 3),
    ]);
    let state = scenario.build().unwrap();
    let wanted = wanted_by(0, false, &scenario, &state, &Memory::default(), 85);
    assert!(offer(&wanted, BuildingKind::Array).is_some(), "{wanted:?}");
}

#[test]
fn an_array_deepens_once_a_crucible_stands() {
    let staged = |crucible: bool, bombard: bool| {
        let mut scenario = settled(0);
        // Where the approach runs just beyond the Array's sight today.
        scenario
            .buildings
            .push(building(0, BuildingKind::Array, 7, 7));
        // Behind the Foundry, so the base's edge stays where it was.
        if crucible {
            scenario
                .buildings
                .push(building(0, BuildingKind::Crucible, 3, 8));
        }
        if bombard {
            scenario.units.extend([
                unit(1, UnitKind::Bombard, 16, 5),
                unit(0, UnitKind::Kestrel, 15, 6),
            ]);
        }
        let state = scenario.build().unwrap();
        let array = state
            .buildings()
            .iter()
            .find(|building| building.kind == BuildingKind::Array)
            .unwrap()
            .id;
        wanted(&scenario, &state, &Memory::default(), 60)
            .iter()
            .any(|(investment, _)| {
                *investment
                    == Investment::Upgrade {
                        building: array,
                        tier: 1,
                    }
            })
    };
    assert!(staged(true, false));
    assert!(!staged(false, false), "a Deep Array needs a Crucible");
    assert!(
        !staged(true, true),
        "a Bombard in range would catch the Array down"
    );
}

#[test]
fn a_barricade_fronts_a_turret_toward_the_enemy() {
    let turret = TilePos::new(7, 5);
    let mut scenario = settled(0);
    scenario
        .buildings
        .push(building(0, BuildingKind::Turret, turret.x, turret.y));
    let state = scenario.build().unwrap();
    let wanted_now = wanted(&scenario, &state, &Memory::default(), 85);
    let (barricade, _) =
        offer(&wanted_now, BuildingKind::Barricade).expect("a Barricade is wanted");
    assert_eq!(
        crate::frame::gap(turret, (1, 1), barricade, (1, 1)),
        1,
        "{barricade:?}"
    );
    assert!(barricade.x > turret.x, "{barricade:?}");

    scenario.buildings.push(building(
        0,
        BuildingKind::Barricade,
        barricade.x,
        barricade.y,
    ));
    let state = scenario.build().unwrap();
    let fronted = wanted(&scenario, &state, &Memory::default(), 85);
    assert!(
        offer(&fronted, BuildingKind::Barricade).is_none(),
        "{fronted:?}"
    );
}

#[test]
fn mirrored_seats_front_a_gun_between_two_outposts_alike() {
    // Each seat's Bastion stands midway between two outlying Extractors, so
    // the outpost it guards ties on distance.
    let rows = [
        "##############################",
        "#............E..E............#",
        "#............................#",
        "#............................#",
        "#............................#",
        "#.1.......................2..#",
        "#............................#",
        "#............................#",
        "#............................#",
        "#............E..E............#",
        "#............................#",
        "##############################",
    ];
    let seat = |name: &str| PlayerSpec {
        name: name.into(),
        team: None,
        scrap: 0,
        bot: true,
        bot_config: Some(config()),
    };
    let (width, height) = (30, 12);
    let both = |kind: BuildingKind, x: i32, y: i32| {
        let (w, h) = kind.size();
        [
            building(0, kind, x, y),
            building(1, kind, width - w - x, height - h - y),
        ]
    };
    let scenario = Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "outposts".into(),
        map: rows.map(str::to_owned).to_vec(),
        players: vec![seat("west"), seat("east")],
        units: vec![harvester(0, 11, 5), harvester(1, width - 12, height - 6)],
        buildings: [
            both(BuildingKind::Extractor, 13, 1),
            both(BuildingKind::Extractor, 13, 9),
            both(BuildingKind::Bastion, 13, 5),
        ]
        .concat(),
        meta: None,
    };
    let state = scenario.build().unwrap();
    let barricade = |player| {
        let wanted = wanted_by(player, true, &scenario, &state, &Memory::default(), 85);
        offer(&wanted, BuildingKind::Barricade)
            .expect("a Barricade is wanted")
            .0
    };
    let west = barricade(0);
    assert_eq!(
        TilePos::new(width - 1 - west.x, height - 1 - west.y),
        barricade(1)
    );
}

#[test]
fn scuttle_charges_mine_the_lanes_of_the_way_in() {
    let charge = |scenario: &Scenario| {
        let state = scenario.build().unwrap();
        offer(
            &wanted(scenario, &state, &Memory::default(), 85),
            BuildingKind::ScuttleCharge,
        )
        .map(|(anchor, _)| anchor)
    };
    let mut scenario = settled(0);
    assert_eq!(charge(&scenario), None, "a charge needs a Fabricator");

    scenario
        .buildings
        .push(building(0, BuildingKind::Fabricator, 3, 1));
    let lanes = map(&scenario);
    let laned = |tile: TilePos| lanes.lane_of(&[FOUNDRY], tile);
    let first = charge(&scenario).expect("a charge is wanted");
    let gap = crate::frame::gap(FOUNDRY, (2, 2), first, (1, 1));
    assert!(
        first.x > FOUNDRY.x + 1 && (1..=5).contains(&gap) && laned(first),
        "{first:?}"
    );

    scenario
        .buildings
        .push(building(0, BuildingKind::ScuttleCharge, first.x, first.y));
    let second = charge(&scenario).expect("a second charge is wanted");
    assert!(
        second != first && second.x > FOUNDRY.x + 1 && laned(second),
        "{first:?} {second:?}"
    );
}

/// The Scuttle Charges West lays where offered, one at a time, until none
/// is, against `stakes` and what `memory` holds.
fn minefield(stakes: defenses::Stakes, memory: &Memory) -> Vec<TilePos> {
    minefield_scored(stakes, memory)
        .into_iter()
        .map(|(anchor, _)| anchor)
        .collect()
}

/// The charges `minefield` lays, each with the score it was offered at.
fn minefield_scored(stakes: defenses::Stakes, memory: &Memory) -> Vec<(TilePos, u32)> {
    let mut scenario = settled(0);
    scenario
        .buildings
        .push(building(0, BuildingKind::Fabricator, 3, 1));
    let mut laid = Vec::new();
    for _ in 0..32 {
        let state = scenario.build().unwrap();
        let offered = wanted_at(0, true, &scenario, &state, memory, 85, stakes);
        let Some((anchor, score)) = offer(&offered, BuildingKind::ScuttleCharge) else {
            return laid;
        };
        laid.push((anchor, score));
        scenario
            .buildings
            .push(building(0, BuildingKind::ScuttleCharge, anchor.x, anchor.y));
    }
    panic!("the minefield never holds the threat off: {laid:?}");
}

#[test]
fn a_minefield_grows_with_the_threat_along_the_way_in() {
    let stance = |stance| defenses::Stakes {
        minimum: crate::missions::minimum(stance),
    };
    let turtle = minefield(stance(BotStance::Turtle), &Memory::default());
    let aggressive = minefield(stance(BotStance::Aggressive), &Memory::default());
    assert!(
        turtle.len() > aggressive.len(),
        "{turtle:?} against {aggressive:?}"
    );

    let quiet = minefield(stakes(), &Memory::default());
    let massed = minefield(stakes(), &remembered("sentinel", 12));
    assert!(massed.len() > quiet.len(), "{massed:?} against {quiet:?}");
}

/// A memory of `count` armed East units of `kind` gathered near East's
/// start.
fn remembered(kind: &str, count: usize) -> Memory {
    let army: Vec<serde_json::Value> = (0..count)
        .map(|index| {
            serde_json::json!({
                "id": 1_000 + index,
                "kind": kind,
                "tile": {"x": 17 + index % 3, "y": 3 + index / 3},
                "seen": 0,
            })
        })
        .collect();
    let army = serde_json::Value::from(army);
    serde_json::from_value(serde_json::json!({
        "census": counted(&army),
        "units": army,
        "failures": [],
        "abandoned": [],
        "raided": [],
        "scouted": [],
        "stuck": [],
        "extractors": [],
    }))
    .unwrap()
}

#[test]
fn a_light_unit_takes_a_whole_blast() {
    // Equal health in all: six Sentinels at a blast each, nine Scuttlers at
    // two thirds of one.
    let stakes = stakes();
    let sentinels = minefield(stakes, &remembered("sentinel", 6));
    let scuttlers = minefield(stakes, &remembered("scuttler", 9));
    assert!(
        scuttlers.len() > sentinels.len(),
        "{scuttlers:?} against {sentinels:?}"
    );
}

#[test]
fn guns_holding_the_way_in_leave_less_for_charges_to_mine() {
    let charges = |turrets: &[(i32, i32)]| {
        let mut scenario = settled(0);
        scenario
            .buildings
            .push(building(0, BuildingKind::Fabricator, 3, 1));
        for (x, y) in turrets {
            scenario
                .buildings
                .push(building(0, BuildingKind::Turret, *x, *y));
        }
        for laid in 0..32 {
            let state = scenario.build().unwrap();
            let offered = wanted(&scenario, &state, &remembered("sentinel", 12), 85);
            let Some((anchor, _)) = offer(&offered, BuildingKind::ScuttleCharge) else {
                return laid;
            };
            scenario
                .buildings
                .push(building(0, BuildingKind::ScuttleCharge, anchor.x, anchor.y));
        }
        panic!("the minefield never holds the threat off");
    };
    let bare = charges(&[]);
    let guarded = charges(&[(7, 5), (8, 4)]);
    assert!(guarded < bare, "{guarded} against {bare}");
}

#[test]
fn every_charge_a_field_still_needs_is_worth_saving_for() {
    let laid = minefield_scored(stakes(), &remembered("sentinel", 12));
    let (_, first) = laid[0];
    assert!(
        first >= ADOPT,
        "premise: the field is worth starting: {laid:?}"
    );
    assert!(
        laid.iter().all(|(_, score)| *score >= ADOPT),
        "saving adopts each charge only at ADOPT or more: {laid:?}"
    );
}

#[test]
fn a_minefield_fills_from_the_foundry_out_toward_the_threat() {
    let laid = minefield(stakes(), &Memory::default());
    assert!(laid.len() > 2, "premise: more than the old ring: {laid:?}");
    let lanes = map(&settled(0));
    for (index, charge) in laid.iter().enumerate() {
        assert!(charge.x > FOUNDRY.x + 1, "{laid:?}");
        assert!(lanes.lane_of(&[FOUNDRY], *charge), "{laid:?}");
        assert!(
            laid[..index]
                .iter()
                .all(|earlier| earlier.x <= charge.x + 1),
            "{laid:?}"
        );
    }
}

#[test]
fn mirrored_seats_watch_bar_and_mine_mirrored_spots() {
    let mut scenario = settled(0);
    scenario.buildings.extend([
        building(0, BuildingKind::Turret, 7, 5),
        building(1, BuildingKind::Turret, 16, 6),
        building(0, BuildingKind::Fabricator, 3, 1),
        building(1, BuildingKind::Fabricator, 19, 9),
    ]);
    let state = scenario.build().unwrap();
    let (width, height) = (state.map().width(), state.map().height());
    let defenses = |player: u8| -> Vec<(BuildingKind, TilePos, u32)> {
        wanted_by(player, true, &scenario, &state, &Memory::default(), 85)
            .into_iter()
            .filter_map(|(investment, score)| match investment {
                Investment::Defense { kind, anchor } => Some((kind, anchor, score)),
                _ => None,
            })
            .collect()
    };
    let west = defenses(0);
    for kind in [
        BuildingKind::Array,
        BuildingKind::Barricade,
        BuildingKind::ScuttleCharge,
    ] {
        assert!(
            west.iter().any(|(wanted, _, _)| *wanted == kind),
            "premise: {kind:?} in {west:?}"
        );
    }
    let mirrored: Vec<_> = west
        .into_iter()
        .map(|(kind, anchor, score)| {
            let (w, h) = kind.size();
            let anchor = TilePos::new(width - w - anchor.x, height - h - anchor.y);
            (kind, anchor, score)
        })
        .collect();
    assert_eq!(mirrored, defenses(1));
}

/// West's start in a pocket whose way out is (6, 6), and a Turret guarding
/// it. The tile at (6, 9) is `second_exit`: open ground, wall or scrap.
fn pocket(second_exit: char) -> Scenario {
    let mut scenario = arena(400);
    scenario.map = [
        "########################",
        "#.....#................#",
        "#.1...#................#",
        "#.....#................#",
        "#.....#................#",
        "#.....#............2...#",
        "#......................#",
        "#.....#................#",
        "#.....#........s.......#",
        match second_exit {
            '.' => "#......................#",
            's' => "#.....s................#",
            _ => "#.....#................#",
        },
        "#.....#........s.......#",
        "########################",
    ]
    .map(str::to_owned)
    .to_vec();
    scenario.players[0].bot_config = Some(fortified());
    scenario.units = vec![harvester(0, 3, 5), harvester(1, 18, 8)];
    scenario
        .buildings
        .push(building(0, BuildingKind::Turret, 4, 6));
    scenario
}

#[test]
fn a_seat_does_not_wall_itself_in() {
    let exit = TilePos::new(6, 6);
    let barricades = |second_exit: char| {
        let scenario = pocket(second_exit);
        let state = scenario.build().unwrap();
        let mut json =
            serde_json::to_value(seat_with(&scenario, 0, fortified()).checkpoint()).unwrap();
        json["saving"] = serde_json::json!({
            "protected": 0,
            "target": {
                "investment": {"defense": {"kind": "barricade", "anchor": {"x": exit.x, "y": exit.y}}},
                "attempt": null,
            },
        });
        let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
        let mut opponent =
            Opponent::restore(&checkpoint, &scenario, &state, map(&scenario)).unwrap();
        builds(&opponent.act(&state, &mut OwnEvents::default()))
            .contains(&(BuildingKind::Barricade, exit))
    };
    assert!(
        barricades('.'),
        "premise: with a second way out the Barricade is bought"
    );
    assert!(
        !barricades('#'),
        "the Barricade would close the only way out"
    );
    let scrapped = pocket('s');
    let state = scrapped.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    assert!(
        !crate::placement::keeps_paths(
            &observation,
            &map(&scrapped),
            BuildingKind::Barricade,
            exit,
            &[]
        ),
        "live scrap closes the second way out until it is mined"
    );
}

#[test]
fn an_exposed_opening_buys_no_tech_before_its_first_turret() {
    let mut scenario = arena(150);
    scenario.units.push(unit(0, UnitKind::Sentinel, 3, 10));
    let state = scenario.build().unwrap();
    // A seat whose income is `per_minute`.
    let built = |per_minute: u32| -> Vec<BuildingKind> {
        let mut opponent = restored_with(
            &seat_with(&scenario, 0, thrifty()),
            &scenario,
            &state,
            |json| {
                json["income"] = serde_json::json!({"previous": null, "per_minute": per_minute});
            },
        );
        builds(&opponent.act(&state, &mut OwnEvents::default()))
            .into_iter()
            .map(|(kind, _)| kind)
            .collect()
    };
    let opening = built(0);
    assert!(
        opening.iter().all(|kind| *kind != BuildingKind::Fabricator),
        "no Turret can be placed yet, so tech waits: {opening:?}"
    );
    // Income that would pay for a Turret every minute settles the opening.
    let settled = built(600);
    assert!(
        settled.contains(&BuildingKind::Turret)
            && settled.iter().all(|kind| *kind != BuildingKind::Fabricator),
        "{settled:?}"
    );
}

#[test]
fn an_upgraded_gun_holds_what_its_upgrades_paid_for() {
    // Wardens stand on the approach, so a second Turret's score tracks how
    // much of them the first one holds.
    let second = |tier: u8| {
        let mut scenario = settled(0);
        let first = offer(
            &wanted(
                &scenario,
                &scenario.build().unwrap(),
                &Memory::default(),
                85,
            ),
            BuildingKind::Turret,
        )
        .expect("a first Turret is wanted")
        .0;
        scenario
            .buildings
            .push(building(0, BuildingKind::Turret, first.x, first.y));
        // A lone Warden: the threat is the stance's minimum army, which a
        // Bulwark holds alone and a base Turret does not.
        scenario.units.push(unit(0, UnitKind::Kestrel, 10, 5));
        scenario.units.push(unit(1, UnitKind::Warden, 13, 5));
        let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
        for entry in value["buildings"].as_array_mut().unwrap() {
            if entry["kind"] == "turret" {
                entry["tier"] = tier.into();
            }
        }
        let state: State = serde_json::from_value(value).unwrap();
        let mut memory = Memory::default();
        memory.observe(&ObservationData::fog_honest(&state, PlayerId(0)));
        offer(
            &wanted(&scenario, &state, &memory, 85),
            BuildingKind::Turret,
        )
        .map_or(0, |(_, score)| score)
    };
    let base = second(0);
    let bulwark = second(2);
    assert!(base > 0, "premise: a lone Turret leaves the approach short");
    assert!(bulwark < base, "{bulwark} against {base}");
}

#[test]
fn an_army_across_a_chasm_adds_nothing_to_a_raider_on_the_seat_s_ground() {
    // A first Turret covers the way in, so a second one's score tracks the
    // threat the first leaves unheld.
    let staged = |across: bool, first: Option<TilePos>| {
        let mut scenario = settled(0);
        for row in &mut scenario.map[1..11] {
            row.replace_range(11..13, "##");
        }
        scenario.units.push(unit(1, UnitKind::Sentinel, 9, 5));
        scenario.units.push(unit(0, UnitKind::Kestrel, 12, 5));
        if across {
            for (x, y) in [(14, 4), (14, 5), (14, 6), (15, 5)] {
                scenario.units.push(unit(1, UnitKind::Warden, x, y));
            }
        }
        if let Some(first) = first {
            scenario
                .buildings
                .push(building(0, BuildingKind::Turret, first.x, first.y));
        }
        let state = scenario.build().unwrap();
        let mut memory = Memory::default();
        memory.observe(&ObservationData::fog_honest(&state, PlayerId(0)));
        offer(
            &wanted_by(0, false, &scenario, &state, &memory, 85),
            BuildingKind::Turret,
        )
    };
    let first = staged(false, None)
        .expect("premise: the raider draws a Turret")
        .0;
    let alone = staged(false, Some(first)).map(|(_, score)| score);
    assert_eq!(staged(true, Some(first)).map(|(_, score)| score), alone);
}

#[test]
fn guns_stand_in_front_of_a_packed_base_off_its_lanes() {
    let mut scenario = settled(400);
    scenario.buildings.extend([
        building(0, BuildingKind::Fabricator, 9, 4),
        building(0, BuildingKind::Crucible, 9, 6),
    ]);
    let state = scenario.build().unwrap();
    let (turret, _) = offer(
        &wanted(&scenario, &state, &Memory::default(), 85),
        BuildingKind::Turret,
    )
    .expect("a Turret guards the base");
    assert!(turret.x >= 11, "beyond the Crucible: {turret:?}");
    assert!(!map(&scenario).lane_of(&[FOUNDRY], turret), "{turret:?}");
}

/// Two rooms joined by a corridor, each seat's workforce along its room's
/// back wall, a Kestrel watching its end of the corridor and a Fabricator
/// out of the way.
fn corridor() -> Scenario {
    rooms(crate::map::tests::CORRIDOR.map(str::to_owned).to_vec())
}

/// [`corridor`]'s staging on two rooms joined however `map` joins them.
fn rooms(map: Vec<String>) -> Scenario {
    let mut scenario = arena(400);
    scenario.map = map;
    scenario.units = (1..=13)
        .flat_map(|y| [(1, y), (2, y)])
        .flat_map(|(x, y)| [harvester(0, x, y), harvester(1, 39 - x, 14 - y)])
        .collect();
    scenario.units.extend([
        unit(0, UnitKind::Kestrel, 14, 7),
        unit(1, UnitKind::Kestrel, 25, 7),
    ]);
    scenario.buildings = vec![
        building(0, BuildingKind::Fabricator, 8, 11),
        building(1, BuildingKind::Fabricator, 30, 2),
    ];
    scenario
}

#[test]
fn a_choke_draws_guns_on_its_home_side_and_charges_across_it() {
    let scenario = corridor();
    let state = scenario.build().unwrap();
    let model = map(&scenario);
    let cut = model.cut(PlayerId(0), PlayerId(1), 0).unwrap();
    let gate = &cut.gates[0];
    let offered = wanted(&scenario, &state, &Memory::default(), 85);
    let (turret, _) = offer(&offered, BuildingKind::Turret).expect("a Turret holds the gate");
    let distance = model.distance(PlayerId(0), turret);
    assert!(
        distance < cut.distance && distance + 50 > cut.distance,
        "{turret:?} at {distance}, the gate at {}",
        cut.distance
    );
    let (charge, _) = offer(&offered, BuildingKind::ScuttleCharge).expect("charges mine the gate");
    assert!(gate.tiles.contains(&charge), "{charge:?} off {gate:?}");
}

#[test]
fn a_gate_inside_the_base_leaves_the_guns_to_its_edge() {
    let mut scenario = corridor();
    let reclaimer = TilePos::new(20, 7);
    scenario.buildings.push(building(
        0,
        BuildingKind::Reclaimer,
        reclaimer.x,
        reclaimer.y,
    ));
    let state = scenario.build().unwrap();
    let model = map(&scenario);
    let (turret, _) = offer(
        &wanted(&scenario, &state, &Memory::default(), 85),
        BuildingKind::Turret,
    )
    .expect("a Turret guards the base");
    assert!(
        model.distance(PlayerId(0), turret) > model.distance(PlayerId(0), reclaimer),
        "in front of the furthest building: {turret:?}"
    );
}

#[test]
fn mirrored_seats_hold_mirrored_gates() {
    let scenario = corridor();
    let state = scenario.build().unwrap();
    let west = wanted_by(0, true, &scenario, &state, &Memory::default(), 85);
    let east = wanted_by(1, true, &scenario, &state, &Memory::default(), 85);
    for kind in [BuildingKind::Turret, BuildingKind::ScuttleCharge] {
        let (west, _) = offer(&west, kind).unwrap();
        let (east, _) = offer(&east, kind).unwrap();
        assert_eq!(TilePos::new(39 - west.x, 14 - west.y), east, "{kind:?}");
    }
}

#[test]
fn an_extractor_out_on_its_own_is_guarded_beside_it() {
    let frame = TilePos::new(20, 4);
    let mut scenario = arena(400);
    scenario.map = super::expansion::FRONTIER.map(str::to_owned).to_vec();
    let mut row: Vec<char> = scenario.map[4].chars().collect();
    row[20] = 'E';
    scenario.map[4] = row.into_iter().collect();
    scenario.units = vec![harvester(0, 4, 3), harvester(0, 5, 3), harvester(1, 35, 10)];
    // Guns already hold the base's way in.
    scenario.buildings = vec![
        building(0, BuildingKind::Extractor, frame.x, frame.y),
        building(0, BuildingKind::Bastion, 6, 4),
        building(0, BuildingKind::Bastion, 6, 8),
        building(0, BuildingKind::Bastion, 9, 2),
        building(0, BuildingKind::Bastion, 9, 10),
        building(0, BuildingKind::Bastion, 10, 6),
    ];
    let state = scenario.build().unwrap();
    let offered = wanted(&scenario, &state, &Memory::default(), 85);
    let (turret, _) = offer(&offered, BuildingKind::Turret).expect("a Turret is wanted");
    assert!(
        (2..=3).contains(&crate::frame::gap(frame, (2, 2), turret, (1, 1))) && turret.x > frame.x,
        "beside the Extractor, toward the threat: {turret:?}, {offered:?}"
    );
}

#[test]
fn an_extractor_out_on_its_own_leaves_the_base_edge_at_its_buildings() {
    let frame = TilePos::new(20, 4);
    let mut scenario = arena(400);
    scenario.map = super::expansion::FRONTIER.map(str::to_owned).to_vec();
    let mut row: Vec<char> = scenario.map[4].chars().collect();
    row[20] = 'E';
    scenario.map[4] = row.into_iter().collect();
    scenario.units = vec![harvester(0, 4, 3), harvester(0, 5, 3), harvester(1, 35, 10)];
    scenario.buildings = vec![building(0, BuildingKind::Extractor, frame.x, frame.y)];
    let state = scenario.build().unwrap();
    let (turret, _) = offer(
        &wanted(&scenario, &state, &Memory::default(), 85),
        BuildingKind::Turret,
    )
    .expect("a Turret guards the base");
    let start = map(&scenario).start(PlayerId(0)).unwrap();
    assert!(
        (2..=3).contains(&crate::frame::gap(start, (2, 2), turret, (1, 1))),
        "beside the Foundry, not out by the Extractor: {turret:?}"
    );
}

#[test]
fn every_gate_of_a_cut_draws_its_own_gun_and_charges() {
    // Too far apart for one gun to hold both.
    let mut scenario = rooms(crate::map::tests::ways(&[1, 2, 12, 13]));
    let model = map(&scenario);
    let cut = model.cut(PlayerId(0), PlayerId(1), 0).unwrap();
    assert_eq!(cut.gates.len(), 2, "premise: two ways through the wall");
    // The gate a site stands nearest.
    let holds = |anchor: TilePos| {
        (0..cut.gates.len()).min_by_key(|index| {
            cut.gates[*index]
                .tiles
                .iter()
                .map(|tile| tile.chebyshev(anchor))
                .min()
        })
    };
    let offered = |scenario: &Scenario, kind: BuildingKind| {
        let state = scenario.build().unwrap();
        offer(&wanted(scenario, &state, &Memory::default(), 85), kind)
            .map_or_else(|| panic!("a {kind:?} is wanted"), |(anchor, _)| anchor)
    };
    for kind in [BuildingKind::Turret, BuildingKind::ScuttleCharge] {
        let first = offered(&scenario, kind);
        let held = holds(first).unwrap_or_else(|| panic!("{kind:?} at {first:?}"));
        scenario.buildings.push(building(0, kind, first.x, first.y));
        let second = offered(&scenario, kind);
        assert_eq!(
            holds(second),
            Some(1 - held),
            "{kind:?} at {first:?}, then {second:?}"
        );
    }
}

#[test]
fn a_threat_on_the_home_side_of_a_cut_is_met_at_the_base() {
    // A dead end off the west room, reaching further from home than the
    // corridor's gate does.
    let mut map: Vec<String> = crate::map::tests::CORRIDOR.map(str::to_owned).to_vec();
    for row in [1, 2] {
        let mut cells: Vec<char> = map[row].chars().collect();
        for cell in &mut cells[15..=20] {
            *cell = '.';
        }
        map[row] = cells.into_iter().collect();
    }
    let charge = |enemy: TilePos| {
        let mut scenario = rooms(map.clone());
        scenario.units.extend([
            unit(0, UnitKind::Kestrel, 17, 2),
            unit(1, UnitKind::Sentinel, enemy.x, enemy.y),
        ]);
        let state = scenario.build().unwrap();
        let mut memory = Memory::default();
        memory.observe(&ObservationData::fog_honest(&state, PlayerId(0)));
        offer(
            &wanted(&scenario, &state, &memory, 85),
            BuildingKind::ScuttleCharge,
        )
        .map(|(anchor, _)| anchor)
        .expect("a charge is wanted")
    };
    let model = map_model(&map);
    let cut = model.cut(PlayerId(0), PlayerId(1), 0).unwrap();
    let gated = |tile: TilePos| cut.gates.iter().any(|gate| gate.tiles.contains(&tile));
    assert!(
        gated(charge(TilePos::new(30, 7))),
        "premise: a threat beyond is met at the gate"
    );
    let pocket = TilePos::new(20, 1);
    assert!(
        model.distance(PlayerId(0), pocket) > cut.distance + 20,
        "premise: further from home than the cut, yet on its home side"
    );
    assert!(
        !gated(charge(pocket)),
        "a threat in the dead end is met at the base"
    );
}

/// The map model of `rows` with [`corridor`]'s seats.
fn map_model(rows: &[String]) -> std::sync::Arc<crate::map::MapModel> {
    map(&rooms(rows.to_vec()))
}

#[test]
fn charges_go_first_to_the_gate_the_guns_leave_open() {
    let mut scenario = rooms(crate::map::tests::ways(&[1, 2, 12, 13]));
    let model = map(&scenario);
    let cut = model.cut(PlayerId(0), PlayerId(1), 0).unwrap();
    let holds = |anchor: TilePos| {
        (0..cut.gates.len()).min_by_key(|index| {
            cut.gates[*index]
                .tiles
                .iter()
                .map(|tile| tile.chebyshev(anchor))
                .min()
        })
    };
    let charge = |scenario: &Scenario| {
        let state = scenario.build().unwrap();
        offer(
            &wanted(scenario, &state, &Memory::default(), 85),
            BuildingKind::ScuttleCharge,
        )
        .map(|(anchor, _)| anchor)
        .expect("a charge is wanted")
    };
    let first = holds(charge(&scenario)).unwrap();
    // Turrets along the way through the gate the first charge went to.
    let gate = &cut.gates[first];
    let mouth = *gate.tiles.iter().min().unwrap();
    for step in [-2, 4, 8] {
        scenario
            .buildings
            .push(building(0, BuildingKind::Turret, mouth.x + step, mouth.y));
    }
    assert_eq!(holds(charge(&scenario)), Some(1 - first));
}

/// West's offer to raise its corner Bastion into a Citadel on [`watched`],
/// with East's `enemy` far out east, a Crucible if `crucible`, and the Array
/// watching the way in if `array`.
fn citadel_offer(enemy: UnitKind, crucible: bool, array: bool) -> Option<u32> {
    let far = [(18, 2), (18, 8), (19, 2), (19, 8), (20, 2), (20, 8)];
    let mut scenario = watched(enemy, &far, &[]);
    scenario
        .buildings
        .push(building(0, BuildingKind::Bastion, 3, 2));
    if crucible {
        scenario
            .buildings
            .push(building(0, BuildingKind::Crucible, 5, 8));
    }
    if !array {
        scenario
            .buildings
            .retain(|building| building.kind != BuildingKind::Array);
    }
    let state = scenario.build().unwrap();
    let bastion = state
        .buildings()
        .iter()
        .find(|building| building.kind == BuildingKind::Bastion)
        .unwrap()
        .id;
    offers(&scenario)
        .into_iter()
        .find(|(investment, _)| {
            *investment
                == Investment::Upgrade {
                    building: bastion,
                    tier: 1,
                }
        })
        .map(|(_, score)| score)
}

#[test]
fn a_citadel_waits_for_a_crucible_and_answers_what_outranges_the_bastion() {
    assert_eq!(
        citadel_offer(UnitKind::Bombard, false, true),
        None,
        "a Citadel needs a Crucible"
    );
    let bombards =
        citadel_offer(UnitKind::Bombard, true, true).expect("Bombards outrange the Bastion");
    let wardens =
        citadel_offer(UnitKind::Warden, true, true).expect("premise: reach counts against Wardens");
    // Six Bombards are worth less than six Wardens, but only the Wardens are
    // in the Bastion's answer already.
    assert!(bombards > wardens, "{bombards} against {wardens}");
}

#[test]
fn against_bombards_a_citadel_outscores_more_guns_they_outrange() {
    // Spotted Bombards shell a Bastion from its own range and a Turret from
    // well past it; a Citadel outranges them. With a Crucible standing, the
    // raise is worth more than another Bastion, and a Turret least.
    let far = [(18, 2), (18, 8), (19, 2), (19, 8), (20, 2), (20, 8)];
    let mut scenario = watched(UnitKind::Bombard, &far, &[]);
    scenario
        .buildings
        .push(building(0, BuildingKind::Bastion, 3, 2));
    scenario
        .buildings
        .push(building(0, BuildingKind::Crucible, 5, 8));
    let offered = offers(&scenario);
    let citadel = offered
        .iter()
        .find(|(investment, _)| matches!(investment, Investment::Upgrade { tier: 1, .. }))
        .map(|(_, score)| *score)
        .expect("a Citadel is offered");
    let score = |kind| offer(&offered, kind).map_or(0, |(_, score)| score);
    let (bastion, turret) = (score(BuildingKind::Bastion), score(BuildingKind::Turret));
    assert!(citadel > bastion, "{citadel} against {bastion}");
    assert!(bastion > turret, "{bastion} against {turret}");
}

#[test]
fn an_upgrade_firing_indirect_shells_counts_only_ground_something_sees() {
    let watched = citadel_offer(UnitKind::Bombard, true, true).expect("the Array spots the way in");
    let blind = citadel_offer(UnitKind::Bombard, true, false).unwrap_or(0);
    assert!(
        blind < watched,
        "{blind} without the Array against {watched}"
    );
}

#[test]
fn a_bastion_is_offered_only_once_a_fabricator_stands() {
    let bastion = |scenario: &Scenario| offer(&offers(scenario), BuildingKind::Bastion);
    let teched = watched(UnitKind::Lancer, &SPREAD, &[]);
    assert!(
        bastion(&teched).is_some(),
        "premise: Lancers draw a Bastion"
    );
    let mut bare = teched;
    bare.buildings
        .retain(|building| building.kind != BuildingKind::Fabricator);
    assert_eq!(bastion(&bare), None, "a Bastion needs a Fabricator");
}

/// West's Turret offer against a lone Warden with a standing Bastion and no
/// Array of its own, and a teammate whose Array watches the way in if
/// `spotted`.
fn turret_beside_a_bastion(spotted: bool) -> u32 {
    let mut scenario = watched(UnitKind::Warden, &SPREAD[..1], &[]);
    scenario
        .buildings
        .retain(|building| building.kind != BuildingKind::Array);
    scenario
        .buildings
        .push(building(0, BuildingKind::Bastion, 5, 3));
    scenario.map[9].replace_range(5..6, "3");
    scenario.players[0].team = Some(0);
    scenario.players[1].team = Some(1);
    scenario.players.push(PlayerSpec {
        name: "ally".into(),
        team: Some(0),
        scrap: 0,
        bot: false,
        bot_config: None,
    });
    if spotted {
        scenario
            .buildings
            .push(building(2, BuildingKind::Array, 11, 5));
    }
    offer(&offers(&scenario), BuildingKind::Turret)
        .expect("a Turret is offered")
        .1
}

#[test]
fn a_standing_bastion_holds_only_ground_something_spots_for_it() {
    let blind = turret_beside_a_bastion(false);
    let spotted = turret_beside_a_bastion(true);
    assert!(
        spotted < blind,
        "a teammate's radar lets the Bastion hold more of the way in: {spotted} against {blind}"
    );
}

#[test]
fn an_emergency_turret_goes_up_beyond_the_raiders_reach() {
    // A Sentinel would kill the Turret's builder before the site stands, and
    // a Lancer the site too.
    let expansion = TilePos::new(14, 8);
    let raider = TilePos::new(18, 10);
    for kind in [UnitKind::Sentinel, UnitKind::Lancer] {
        let mut scenario = arena(200);
        scenario
            .buildings
            .push(building(0, BuildingKind::Foundry, expansion.x, expansion.y));
        scenario.units.push(unit(1, kind, raider.x, raider.y));
        let state = scenario.build().unwrap();
        let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
        let turrets: Vec<TilePos> = builds(&commands)
            .into_iter()
            .filter(|(built, _)| *built == BuildingKind::Turret)
            .map(|(_, anchor)| anchor)
            .collect();
        assert!(
            kind == UnitKind::Lancer || !turrets.is_empty(),
            "a spot beyond a Sentinel still guards the Foundry: {commands:?}"
        );
        let reach = kind.stats().weapons[0].range;
        let centre = (2 * i64::from(raider.x) + 1, 2 * i64::from(raider.y) + 1);
        for anchor in turrets {
            assert!(
                !super::layout::within(BuildingKind::Turret, anchor, centre, reach),
                "{kind:?} reaches {anchor:?}"
            );
        }
    }
}

#[test]
fn no_emergency_turret_goes_where_the_attackers_would_pull_its_site_down() {
    // One Sentinel at the expansion draws a Turret (see above); a crowd of
    // them around it would shoot the site down before it stands.
    let expansion = TilePos::new(14, 8);
    let mut scenario = arena(200);
    scenario
        .buildings
        .push(building(0, BuildingKind::Foundry, expansion.x, expansion.y));
    for (x, y) in [
        (16, 10),
        (17, 10),
        (16, 9),
        (17, 9),
        (18, 9),
        (17, 8),
        (16, 7),
        (17, 7),
    ] {
        scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
    }
    let state = scenario.build().unwrap();
    let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands)
            .iter()
            .all(|(kind, _)| *kind != BuildingKind::Turret),
        "{commands:?}"
    );
}

#[test]
fn an_outpost_gets_no_turret_in_front_of_an_army_but_home_does() {
    // On an arena drawn out in the middle, a lone Sentinel by the expansion
    // draws a Turret beyond its reach, and so do three, which a Turret beats.
    // With two Wardens standing behind it instead, out of reach of every spot
    // but near enough to fight over the site, the Turret would only feed them
    // its price and builder, so none goes up. The same group at home still
    // meets home's Turret.
    let turrets = |raiders: &[(UnitKind, i32, i32)]| {
        let mut scenario = super::missions::widened(arena(400), 12, 20);
        scenario
            .buildings
            .push(building(0, BuildingKind::Foundry, 24, 8));
        for (kind, x, y) in raiders {
            scenario.units.push(unit(1, *kind, *x, *y));
        }
        let state = scenario.build().unwrap();
        let commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
        builds(&commands)
            .into_iter()
            .filter(|(built, _)| *built == BuildingKind::Turret)
            .map(|(_, anchor)| anchor)
            .collect::<Vec<_>>()
    };
    let sentinel = UnitKind::Sentinel;
    let lone = turrets(&[(sentinel, 28, 10)]);
    assert!(
        lone.iter().any(|anchor| anchor.x > 20),
        "premise: a lone raider draws an outpost Turret: {lone:?}"
    );
    let beaten = turrets(&[(sentinel, 28, 10), (sentinel, 31, 9), (sentinel, 31, 10)]);
    assert!(beaten.iter().any(|anchor| anchor.x > 20), "{beaten:?}");
    let army = turrets(&[
        (sentinel, 28, 10),
        (UnitKind::Warden, 31, 9),
        (UnitKind::Warden, 31, 10),
    ]);
    assert!(army.iter().all(|anchor| anchor.x < 20), "{army:?}");
    let home = turrets(&[
        (sentinel, 9, 5),
        (UnitKind::Warden, 12, 4),
        (UnitKind::Warden, 12, 5),
        (sentinel, 12, 6),
    ]);
    assert!(!home.is_empty(), "home still raises its Turret");
}

#[test]
fn mirrored_outposts_are_judged_alike_for_a_turret() {
    // Each seat's expansion with a raider and two more behind it, rotated
    // half a turn: the two seats raise the same Turrets, or none, mirrored.
    let mut scenario = super::missions::widened(arena(400), 12, 20);
    let (width, height) = (44, 12);
    let (w, h) = BuildingKind::Foundry.size();
    let west = (24, 8);
    let east = (width - west.0 - w, height - west.1 - h);
    scenario
        .buildings
        .push(building(0, BuildingKind::Foundry, west.0, west.1));
    scenario
        .buildings
        .push(building(1, BuildingKind::Foundry, east.0, east.1));
    for (x, y) in [(28, 10), (31, 9), (31, 10)] {
        scenario.units.push(unit(1, UnitKind::Sentinel, x, y));
        scenario
            .units
            .push(unit(0, UnitKind::Sentinel, width - 1 - x, height - 1 - y));
    }
    let state = scenario.build().unwrap();
    assert_eq!(state.map().width(), width, "premise: the arena's width");
    let west_commands = seat_with(&scenario, 0, thrifty()).act(&state, &mut OwnEvents::default());
    let east_commands = seat_with(&scenario, 1, thrifty()).act(&state, &mut OwnEvents::default());
    let turrets = |commands: &[PlayerCommand]| -> Vec<TilePos> {
        builds(commands)
            .into_iter()
            .filter(|(kind, _)| *kind == BuildingKind::Turret)
            .map(|(_, anchor)| anchor)
            .collect()
    };
    let (tw, th) = BuildingKind::Turret.size();
    let mirrored: Vec<TilePos> = turrets(&west_commands)
        .into_iter()
        .map(|a| TilePos::new(width - a.x - tw, height - a.y - th))
        .collect();
    assert_eq!(mirrored, turrets(&east_commands));
}

#[test]
fn a_site_is_judged_by_its_footprint_on_either_side() {
    // Three Wardens seven empty tiles from a Bastion's footprint, once on
    // its west and once on its east, each in a West scout's sight: the same
    // force at the same distance, so the same verdict either way.
    let (bw, _) = BuildingKind::Bastion.size();
    let anchor = TilePos::new(30, 4);
    let verdict = |x: i32| {
        let mut scenario = super::missions::widened(arena(400), 12, 20);
        scenario
            .buildings
            .push(building(0, BuildingKind::Foundry, 24, 8));
        for y in 1..=3 {
            scenario.units.push(unit(1, UnitKind::Warden, x, y));
        }
        scenario.units.push(unit(0, UnitKind::Surveyor, x - 1, 2));
        let state = scenario.build().unwrap();
        let observation = ObservationData::fog_honest(&state, PlayerId(0));
        assert_eq!(
            observation
                .enemy_units
                .iter()
                .filter(|enemy| enemy.kind == UnitKind::Warden)
                .count(),
            3,
            "premise: West sees the Wardens"
        );
        crate::missions::meeting::overruns(
            &observation,
            &crate::memory::Memory::default(),
            &map(&scenario),
            BuildingKind::Bastion,
            anchor,
        )
    };
    let west = anchor.x - 8;
    let east = anchor.x + bw + 7;
    assert_eq!(verdict(west), verdict(east));
    assert!(
        verdict(west),
        "premise: three Wardens outweigh a Bastion alone"
    );
}

#[test]
fn aircraft_that_hit_ground_beside_a_site_hold_it() {
    // Three Wardens near a Bastion's site away from home, in a West scout's
    // sight, outweigh it alone; West's Buzzards beside the site hold them as
    // well as ground units would.
    let anchor = TilePos::new(30, 4);
    let verdict = |buzzards: bool| {
        let mut scenario = super::missions::widened(arena(400), 12, 20);
        scenario
            .buildings
            .push(building(0, BuildingKind::Foundry, 24, 8));
        for y in 1..=3 {
            scenario.units.push(unit(1, UnitKind::Warden, 39, y));
        }
        scenario.units.push(unit(0, UnitKind::Surveyor, 37, 2));
        if buzzards {
            for x in 29..=31 {
                scenario.units.push(unit(0, UnitKind::Buzzard, x, 7));
            }
        }
        let state = scenario.build().unwrap();
        let observation = ObservationData::fog_honest(&state, PlayerId(0));
        crate::missions::meeting::overruns(
            &observation,
            &crate::memory::Memory::default(),
            &map(&scenario),
            BuildingKind::Bastion,
            anchor,
        )
    };
    assert!(verdict(false), "premise: the Wardens overrun the site");
    assert!(!verdict(true), "Buzzards beside it hold them");
}

/// The arena with West's Fabricator up and a Turret east of its Foundry,
/// and East's `attackers` beyond it.
fn turret_under(attackers: &[(UnitKind, i32, i32)]) -> Scenario {
    let mut scenario = arena(600);
    scenario.buildings.extend([
        building(0, BuildingKind::Fabricator, 3, 8),
        building(0, BuildingKind::Turret, 7, 5),
    ]);
    for (kind, x, y) in attackers {
        scenario.units.push(unit(1, *kind, *x, *y));
    }
    scenario
}

#[test]
fn lancers_that_outrange_the_turret_draw_its_upgrade() {
    // Three Lancers outrange the Turret guarding the Foundry: it answers
    // none of them, so it covers nothing. A Heavy Turret reaches them, and
    // raising this one holds them off for less than a new Bastion would.
    let lancers = [
        (UnitKind::Lancer, 12, 4),
        (UnitKind::Lancer, 12, 5),
        (UnitKind::Lancer, 12, 6),
    ];
    let scenario = turret_under(&lancers);
    let state = scenario.build().unwrap();
    let turret = state
        .buildings()
        .iter()
        .find(|building| building.player == PlayerId(0) && building.kind == BuildingKind::Turret)
        .unwrap()
        .id;
    for difficulty in [BotDifficulty::Standard, BotDifficulty::Prime] {
        let commands =
            seat_with(&scenario, 0, rung(difficulty)).act(&state, &mut OwnEvents::default());
        let raised: Vec<BuildingId> = commands_of(&commands, |command| match command {
            Command::UpgradeBuilding { building } => Some(*building),
            _ => None,
        });
        assert_eq!(raised, [turret], "{difficulty:?}: {commands:?}");
    }
}

#[test]
fn lancers_with_no_gun_to_raise_draw_an_emergency_bastion() {
    // The same Lancers with no gun beside the Foundry: a Bastion outranges
    // them, and a new Turret would not.
    let mut scenario = arena(600);
    scenario
        .buildings
        .push(building(0, BuildingKind::Fabricator, 3, 8));
    for y in 4..=6 {
        scenario.units.push(unit(1, UnitKind::Lancer, 12, y));
    }
    let state = scenario.build().unwrap();
    let commands =
        seat_with(&scenario, 0, rung(BotDifficulty::Prime)).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands)
            .iter()
            .any(|(kind, anchor)| *kind == BuildingKind::Bastion
                && crate::frame::gap(FOUNDRY, (2, 2), *anchor, (2, 2)) <= 3),
        "{commands:?}"
    );
}

#[test]
fn an_emergency_against_what_a_turret_answers_stays_a_turret() {
    // A Sentinel near the base, with a Fabricator up and no gun yet: a
    // Turret holds it off for less than a Bastion would.
    let mut scenario = arena(600);
    scenario
        .buildings
        .push(building(0, BuildingKind::Fabricator, 3, 8));
    scenario.units.push(unit(1, UnitKind::Sentinel, 9, 5));
    let state = scenario.build().unwrap();
    let commands =
        seat_with(&scenario, 0, rung(BotDifficulty::Prime)).act(&state, &mut OwnEvents::default());
    let guns: Vec<BuildingKind> = builds(&commands)
        .into_iter()
        .map(|(kind, _)| kind)
        .filter(|kind| matches!(kind, BuildingKind::Turret | BuildingKind::Bastion))
        .collect();
    assert!(
        !guns.is_empty() && guns.iter().all(|kind| *kind == BuildingKind::Turret),
        "{commands:?}"
    );
}

#[test]
fn no_emergency_gun_goes_up_against_guns_that_outrange_every_one() {
    // Bombards outrange both a Turret and a Bastion: no emergency gun answers
    // them, so none goes up; defenders go at them instead.
    let scenario = turret_under(&[
        (UnitKind::Bombard, 15, 4),
        (UnitKind::Bombard, 15, 6),
        (UnitKind::Kestrel, 11, 5),
    ]);
    let state = scenario.build().unwrap();
    let commands =
        seat_with(&scenario, 0, rung(BotDifficulty::Prime)).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands)
            .iter()
            .all(|(kind, _)| !matches!(kind, BuildingKind::Turret | BuildingKind::Bastion)),
        "{commands:?}"
    );
}

#[test]
fn an_unaffordable_bastion_leaves_a_cheaper_emergency_elsewhere_its_turret() {
    // Lancers by the Foundry call for a Bastion the bank cannot pay for yet;
    // a Sentinel at a Fabricator far off calls for a Turret it can. With both
    // producers busy, no unit answers first, and the Fabricator still gets
    // its Turret.
    let mut scenario = field();
    scenario.players[0].scrap = 150;
    scenario
        .buildings
        .push(building(0, BuildingKind::Fabricator, 30, 19));
    scenario
        .units
        .extend([harvester(0, 5, 13), harvester(0, 6, 13)]);
    for y in 9..=11 {
        scenario.units.push(unit(1, UnitKind::Lancer, 11, y));
    }
    scenario.units.push(unit(1, UnitKind::Sentinel, 35, 20));
    let built = scenario.build().unwrap();
    let mut value = serde_json::to_value(&built).unwrap();
    for entry in value["buildings"].as_array_mut().unwrap() {
        match entry["kind"].as_str() {
            Some("foundry") if entry["player"] == 0 => {
                entry["queue"] = serde_json::json!(["sentinel", "sentinel"]);
            }
            Some("fabricator") => entry["queue"] = serde_json::json!(["lancer", "lancer"]),
            _ => {}
        }
    }
    let state: State = serde_json::from_value(value).unwrap();
    let commands =
        seat_with(&scenario, 0, rung(BotDifficulty::Prime)).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands).iter().any(|(kind, anchor)| {
            *kind == BuildingKind::Turret
                && crate::frame::gap(
                    TilePos::new(30, 19),
                    BuildingKind::Fabricator.size(),
                    *anchor,
                    (1, 1),
                ) <= 4
        }),
        "{commands:?}"
    );
}

#[test]
fn a_turret_still_firing_at_some_attackers_is_not_raised_under_them() {
    // Lancers outrange the Turret, but the Sentinels with them do not, and
    // the Turret is firing at those: raising it would take it down as a
    // site in the middle of the fight.
    let scenario = turret_under(&[
        (UnitKind::Lancer, 12, 4),
        (UnitKind::Lancer, 12, 5),
        (UnitKind::Lancer, 12, 6),
        (UnitKind::Sentinel, 10, 5),
        (UnitKind::Sentinel, 10, 6),
    ]);
    let state = scenario.build().unwrap();
    let commands =
        seat_with(&scenario, 0, rung(BotDifficulty::Prime)).act(&state, &mut OwnEvents::default());
    let raised: Vec<BuildingId> = commands_of(&commands, |command| match command {
        Command::UpgradeBuilding { building } => Some(*building),
        _ => None,
    });
    assert!(raised.is_empty(), "{commands:?}");
}

#[test]
fn a_deep_bore_refit_beside_the_foundry_holds_back_no_emergency() {
    // An Extractor beside the Foundry is being refitted into a Deep Bore. It
    // is no gun, so a Sentinel by the base still draws an emergency Turret.
    let mut scenario = arena(600);
    scenario.map[4].replace_range(8..=8, "E");
    scenario
        .buildings
        .push(building(0, BuildingKind::Extractor, 8, 4));
    scenario.units.push(unit(1, UnitKind::Sentinel, 11, 5));
    let built = scenario.build().unwrap();
    let mut value = serde_json::to_value(&built).unwrap();
    for entry in value["buildings"].as_array_mut().unwrap() {
        if entry["kind"] == "extractor" {
            entry["tier"] = 1.into();
            entry["phase"] =
                serde_json::json!({ "phase": "upgrading", "progress": 1, "prior_hp": 1 });
        }
    }
    let state: State = serde_json::from_value(value).unwrap();
    let commands =
        seat_with(&scenario, 0, rung(BotDifficulty::Prime)).act(&state, &mut OwnEvents::default());
    assert!(
        builds(&commands)
            .iter()
            .any(|(kind, _)| *kind == BuildingKind::Turret),
        "{commands:?}"
    );
}
