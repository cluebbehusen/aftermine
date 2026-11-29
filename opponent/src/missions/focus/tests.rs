use super::*;
use aftermine_sim::{PlayerId, Scenario, UnitKind};

/// The strip field, with a chasm when `chasm` holds; West's `members` and one
/// East `enemy`, each as kind and tile.
fn field(chasm: bool, members: &[(UnitKind, i32, i32)], enemy: (UnitKind, i32, i32)) -> Scenario {
    let units: Vec<_> = members
        .iter()
        .map(|&(kind, x, y)| (0, kind, x, y))
        .chain([(1, enemy.0, enemy.1, enemy.2)])
        .collect();
    crate::tests::match_on(crate::tests::strip(chasm), &["West", "East"], &units)
}

/// How many of West's units `shooters` would focus on East's unit.
fn focused(scenario: &Scenario) -> usize {
    let state = scenario.build().unwrap();
    let map = MapModel::from_scenario(scenario).unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let members: Vec<&UnitObs> = observation.my_units.iter().collect();
    let east = state
        .units()
        .iter()
        .find(|unit| unit.player == PlayerId(1))
        .unwrap();
    let enemy = UnitObs {
        id: east.id,
        player: east.player,
        kind: east.kind,
        tile: east.tile(),
        ..*members[0]
    };
    shooters(&map, &members, &enemy).len()
}

#[test]
fn a_diagonal_enemy_inside_the_old_square_but_out_of_straight_reach_is_not_focused() {
    let sentinel = |x, y| (UnitKind::Sentinel, x, y);
    let near = field(false, &[sentinel(4, 4)], sentinel(6, 5));
    assert_eq!(focused(&near), 1, "about 2.2 tiles away");
    let diagonal = field(false, &[sentinel(4, 4)], sentinel(7, 7));
    assert_eq!(focused(&diagonal), 0, "3 tiles each way is 4.2 in a line");
}

#[test]
fn ground_members_never_focus_an_enemy_across_ground_they_cannot_walk() {
    let sentinel = |x, y| (UnitKind::Sentinel, x, y);
    assert_eq!(focused(&field(false, &[sentinel(7, 4)], sentinel(9, 4))), 1);
    assert_eq!(
        focused(&field(true, &[sentinel(7, 4)], sentinel(9, 4))),
        0,
        "in range, but across the chasm"
    );
}

#[test]
fn nothing_focuses_an_enemy_behind_terrain_that_stops_its_shot() {
    let behind = |terrain: &str, member: (UnitKind, i32, i32), enemy| {
        let mut scenario = field(false, &[member], enemy);
        scenario.map[4].replace_range(10..11, terrain);
        focused(&scenario)
    };
    let sentinel = (UnitKind::Sentinel, 9, 4);
    let target = (UnitKind::Sentinel, 11, 4);
    assert_eq!(behind(".", sentinel, target), 1, "premise: in reach");
    assert_eq!(behind("#", sentinel, target), 0, "rock, ground round it");
    let gun = (UnitKind::Avalanche, 6, 4);
    let far = (UnitKind::Sentinel, 14, 4);
    assert_eq!(behind("#", gun, far), 1, "shells arc over rock");
    assert_eq!(behind("^", gun, far), 0, "but not over a peak");
}

#[test]
fn a_sapper_beside_a_ground_member_threatens_it() {
    let scenario = field(
        false,
        &[(UnitKind::Sentinel, 4, 4)],
        (UnitKind::Sapper, 5, 4),
    );
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let members: Vec<&UnitObs> = observation.my_units.iter().collect();
    let [sapper] = &observation.enemy_units[..] else {
        panic!("premise: the Sapper is in sight");
    };
    assert!(threatens(sapper, &members));
}

#[test]
fn a_gun_never_focuses_an_enemy_inside_its_minimum_range() {
    let enemy = (UnitKind::Sentinel, 14, 4);
    let close = field(false, &[(UnitKind::Avalanche, 12, 4)], enemy);
    assert_eq!(focused(&close), 0);
    let clear = field(false, &[(UnitKind::Avalanche, 6, 4)], enemy);
    assert_eq!(focused(&clear), 1);
}

/// West's units and East's single unit on `scenario`, as `outranged` and
/// `shooters` see them.
fn closers(scenario: &Scenario) -> (usize, usize) {
    let state = scenario.build().unwrap();
    let map = MapModel::from_scenario(scenario).unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let members: Vec<&UnitObs> = observation.my_units.iter().collect();
    let enemy = observation
        .enemy_units
        .first()
        .expect("premise: East's unit is in sight");
    (
        outranged(&observation, &map, &members, enemy).len(),
        shooters(&map, &members, enemy).len(),
    )
}

#[test]
fn members_a_shooter_outranges_close_on_it_and_one_that_reaches_shoots() {
    // A Sentinel and a Lancer five tiles off: the Lancer hits it from beyond
    // its reach, so it closes on the Lancer, while one that already reaches
    // shoots. A chasm between them leaves nobody to close.
    let sentinel = |x, y| (UnitKind::Sentinel, x, y);
    let lancer = (UnitKind::Lancer, 9, 4);
    assert_eq!(
        closers(&field(false, &[sentinel(4, 4), sentinel(2, 6)], lancer)),
        (1, 0)
    );
    assert_eq!(
        closers(&field(false, &[sentinel(4, 4), sentinel(7, 4)], lancer)),
        (1, 1),
        "one in reach shoots while the other closes"
    );
    assert_eq!(
        closers(&field(true, &[sentinel(4, 4)], lancer)),
        (0, 0),
        "across the chasm"
    );
}

#[test]
fn a_member_in_reach_focuses_without_waiting_for_one_out_of_it() {
    let sentinel = |x, y| (UnitKind::Sentinel, x, y);
    assert_eq!(
        focused(&field(
            false,
            &[sentinel(7, 4), sentinel(2, 6)],
            sentinel(9, 4)
        )),
        1
    );
}

#[test]
fn a_target_is_worth_the_fire_it_turns_on_the_members_times_theirs_over_its_health() {
    let scenario = field(
        false,
        &[(UnitKind::Sentinel, 4, 4), (UnitKind::Sentinel, 4, 5)],
        (UnitKind::Sentinel, 6, 4),
    );
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let members: Vec<&UnitObs> = observation.my_units.iter().collect();
    let enemy = &observation.enemy_units[0];
    let target = Sighted::Unit(enemy);
    // A Sentinel's gun: 10 a hit every 20 ticks, 500 a thousand ticks.
    let rate = 10 * 1_000 / 20;
    let hp = u128::from(enemy.hp);
    assert_eq!(
        worth(target, &members, &members[..1]),
        rate * rate * 1_000 / hp
    );
    assert_eq!(
        worth(target, &members, &members),
        2 * rate * rate * 1_000 / hp,
        "two shooters stop it twice as fast"
    );
    // A Flakhound cannot hit them: it counts at half its rate and one more.
    let scenario = field(
        false,
        &[(UnitKind::Sentinel, 4, 4)],
        (UnitKind::Flakhound, 6, 4),
    );
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let members: Vec<&UnitObs> = observation.my_units.iter().collect();
    let flak = &observation.enemy_units[0];
    let weapon = &UnitKind::Flakhound.stats().weapons[0];
    let half = u128::from(weapon.damage) * 1_000 / u128::from(weapon.cooldown_ticks) / 2 + 1;
    assert_eq!(
        worth(Sighted::Unit(flak), &members, &members),
        half * rate * 1_000 / u128::from(flak.hp)
    );
}

#[test]
fn a_defense_falling_back_closes_on_nothing_until_it_reaches_its_post() {
    // A Lancer outranges a defending Sentinel: engaged, it closes on the
    // Lancer; falling back to a post far behind it, it keeps going, but
    // back at the post it closes rather than stand under the Lancer's fire.
    let scenario = field(
        false,
        &[(UnitKind::Sentinel, 4, 4)],
        (UnitKind::Lancer, 9, 4),
    );
    let state = scenario.build().unwrap();
    let map = MapModel::from_scenario(&scenario).unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let frame = HomeFrame::of(&observation, &map).unwrap();
    let sentinel = observation.my_units[0].id;
    let foundry = observation.my_buildings[0].id;
    let ordered = |falls: Option<TilePos>| {
        let mut missions: Missions = serde_json::from_value(serde_json::json!({
            "next": 1,
            "list": [{
                "id": 0,
                "task": {"task": "defend", "asset": foundry.0, "phase": {"engage": {"focus": null}}},
                "since": 0,
                "units": [sentinel],
                "goal": {"x": 4, "y": 4},
            }],
        }))
        .unwrap();
        let mut ledger = Ledger::new(PlayerId(0), 0, 10);
        ledger.pursue(
            0,
            crate::decision::Pursued {
                back: super::super::Back::Hunt(TilePos::new(4, 4)),
                holds: false,
                falls,
            },
        );
        missions.focus(
            &observation,
            &map,
            frame,
            BotDifficulty::Standard,
            &mut ledger,
        );
        ledger.ordered_units()
    };
    assert_eq!(ordered(None), [sentinel], "premise: engaged, it closes");
    assert!(ordered(Some(TilePos::new(0, 8))).is_empty());
    assert_eq!(ordered(Some(TilePos::new(4, 5))), [sentinel], "at the post");
}

#[test]
fn a_shooter_s_every_gun_on_a_target_counts_toward_its_worth() {
    // A Roc's two guns both fire on a Sentinel: they stop it twice as fast
    // as one would.
    let scenario = field(false, &[(UnitKind::Roc, 4, 4)], (UnitKind::Sentinel, 6, 4));
    let state = scenario.build().unwrap();
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    let members: Vec<&UnitObs> = observation.my_units.iter().collect();
    let enemy = &observation.enemy_units[0];
    let guns = UnitKind::Roc.stats().weapons;
    assert_eq!(guns.len(), 2, "premise: two guns");
    let target = Sighted::Unit(enemy);
    let one: u64 = rate(&guns[0], guns[0].damage);
    let danger: u64 = enemy
        .kind
        .stats()
        .weapons
        .iter()
        .filter(|weapon| weapon.targets.covers(members[0].body_domain()))
        .map(|weapon| rate(weapon, weapon.damage))
        .sum();
    let danger = if danger > 0 {
        danger
    } else {
        enemy
            .kind
            .stats()
            .weapons
            .iter()
            .map(|weapon| rate(weapon, weapon.damage))
            .sum::<u64>()
            / 2
            + 1
    };
    assert_eq!(
        worth(target, &members, &members),
        u128::from(danger) * u128::from(2 * one) * 1_000 / u128::from(enemy.hp)
    );
}

#[test]
fn a_shooter_outranging_the_focus_radius_is_closed_on() {
    // A Piledriver's direct gun hits a Sentinel seven tiles off, past the
    // radius members otherwise look for outranging shooters within.
    let piledriver = (UnitKind::Piledriver, 11, 4);
    assert_eq!(
        closers(&field(false, &[(UnitKind::Sentinel, 4, 4)], piledriver)).0,
        1
    );
}
