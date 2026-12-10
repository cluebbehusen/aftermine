use super::*;
use aftermine_sim::scenario::{BuildingSpec, PlayerSpec, ScenarioMode, UnitSpec};
use aftermine_sim::stats::RULES;
use aftermine_sim::{AttackTarget, Command, PlayerCommand, PlayerId, Scenario};

/// A 32-wide, 12-deep field: West's start at (2, 2) and East's at
/// (28, 2), each seat with `scrap`, plus the given units and buildings.
fn field(
    scrap: u32,
    units: &[(u8, UnitKind, i32, i32)],
    buildings: &[(u8, BuildingKind, i32, i32)],
) -> Scenario {
    let ground = ".".repeat(32);
    let mut map = vec![ground.clone(); 12];
    let mut top: Vec<char> = ground.chars().collect();
    top[2] = '1';
    top[28] = '2';
    map[2] = top.into_iter().collect();
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "ledger".into(),
        map,
        players: (0..2)
            .map(|seat| PlayerSpec {
                name: format!("seat {seat}"),
                team: None,
                scrap,
                bot: false,
                bot_config: None,
            })
            .collect(),
        units: units
            .iter()
            .map(|&(player, kind, x, y)| UnitSpec { player, kind, x, y })
            .collect(),
        buildings: buildings
            .iter()
            .map(|&(player, kind, x, y)| BuildingSpec { player, kind, x, y })
            .collect(),
        meta: None,
    }
}

/// Plays `state` for `ticks`, issuing `orders` on the first tick, and
/// returns the ledgers.
fn play(mut state: State, ticks: u64, orders: Vec<PlayerCommand>) -> (State, Vec<SeatLedger>) {
    let mut ledger = ImpactLedger::new(&state);
    let mut orders = Some(orders);
    for _ in 0..ticks {
        let report = state.tick(&orders.take().unwrap_or_default());
        ledger.observe(&state, &report);
    }
    let ledgers = ledger.finish(&state);
    (state, ledgers)
}

fn unit_at(state: &State, x: i32, y: i32) -> UnitId {
    state
        .units()
        .iter()
        .find(|unit| unit.tile() == TilePos::new(x, y))
        .unwrap()
        .id
}

fn building(state: &State, player: u8, kind: BuildingKind) -> BuildingId {
    state
        .buildings()
        .iter()
        .find(|building| building.player == PlayerId(player) && building.kind == kind)
        .unwrap()
        .id
}

fn order(player: u8, command: Command) -> PlayerCommand {
    PlayerCommand {
        player: PlayerId(player),
        command,
    }
}

fn unit(ledgers: &[SeatLedger], seat: usize, kind: &str) -> KindLedger {
    ledgers[seat].units.get(kind).cloned().unwrap_or_default()
}

fn built(ledgers: &[SeatLedger], seat: usize, kind: &str) -> KindLedger {
    ledgers[seat]
        .buildings
        .get(kind)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_kill_is_credited_to_its_shooter_at_the_victims_worth() {
    let scenario = field(
        0,
        &[
            (0, UnitKind::Sentinel, 14, 6),
            (1, UnitKind::Harvester, 16, 6),
        ],
        &[],
    );
    let (_, ledgers) = play(scenario.build().unwrap(), 600, Vec::new());
    let sentinel = unit(&ledgers, 0, "sentinel");
    let harvester = unit(&ledgers, 1, "harvester");
    let cost = u64::from(UnitKind::Harvester.stats().cost);
    assert_eq!(harvester.taken, cost, "{harvester:?}");
    assert_eq!(harvester.deaths, 1);
    assert_eq!(sentinel.dealt.workers, cost, "{sentinel:?}");
    assert_eq!(sentinel.dealt.total(), cost);
    assert_eq!(
        sentinel.dealt.field + sentinel.dealt.home + sentinel.dealt.away,
        cost
    );
    assert_eq!(ledgers[1].unattributed, 0);
}

#[test]
fn shooters_that_hit_one_victim_split_its_loss() {
    let scenario = field(
        0,
        &[
            (0, UnitKind::Sentinel, 14, 5),
            (0, UnitKind::Warden, 14, 7),
            (1, UnitKind::Sentinel, 16, 6),
        ],
        &[],
    );
    let (_, ledgers) = play(scenario.build().unwrap(), 600, Vec::new());
    let (sentinel, warden) = (unit(&ledgers, 0, "sentinel"), unit(&ledgers, 0, "warden"));
    let victim = unit(&ledgers, 1, "sentinel");
    assert_eq!(victim.deaths, 1);
    assert!(sentinel.dealt.army > 0 && warden.dealt.army > 0);
    assert!(
        (sentinel.dealt.army + warden.dealt.army).abs_diff(victim.taken) <= 1,
        "{sentinel:?} {warden:?} {victim:?}"
    );
}

#[test]
fn a_shell_is_credited_to_its_gun_and_to_the_spotter_that_saw_its_target() {
    let scenario = field(
        0,
        &[(0, UnitKind::Bombard, 8, 6), (0, UnitKind::Kestrel, 15, 6)],
        &[(1, BuildingKind::Barricade, 16, 6)],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let bombard = unit_at(&state, 8, 6);
    let barricade = building(&state, 1, BuildingKind::Barricade);
    assert!(
        UnitKind::Bombard.stats().vision < 8,
        "premise: beyond its sight"
    );
    let (_, ledgers) = play(
        state,
        1_200,
        vec![order(
            0,
            Command::Attack {
                units: vec![bombard],
                target: AttackTarget::Building(barricade),
                queue: false,
            },
        )],
    );
    let gun = unit(&ledgers, 0, "bombard");
    assert!(gun.dealt.buildings > 0, "{gun:?}");
    assert!(unit(&ledgers, 0, "kestrel").enabled > 0);
    assert_eq!(gun.enabled, 0);
}

#[test]
fn a_charge_is_credited_with_what_its_blast_does() {
    let scenario = field(
        0,
        &[(0, UnitKind::Sentinel, 12, 6)],
        &[(1, BuildingKind::ScuttleCharge, 16, 6)],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let sentinel = unit_at(&state, 12, 6);
    let (_, ledgers) = play(
        state,
        400,
        vec![order(
            0,
            Command::Run {
                units: vec![sentinel],
                goal: TilePos::new(20, 6),
                queue: false,
            },
        )],
    );
    let charge = built(&ledgers, 1, "scuttle charge");
    assert!(charge.dealt.army > 0, "{charge:?}");
    assert_eq!(charge.dealt.army, unit(&ledgers, 0, "sentinel").taken);
    assert_eq!(
        (charge.taken, ledgers[1].unattributed),
        (0, 0),
        "a charge spending itself is no one's damage"
    );
}

#[test]
fn a_sapper_is_credited_with_its_blast() {
    let scenario = field(
        0,
        &[(0, UnitKind::Sapper, 14, 6)],
        &[(1, BuildingKind::Barricade, 16, 6)],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let sapper = unit_at(&state, 14, 6);
    let barricade = building(&state, 1, BuildingKind::Barricade);
    let (_, ledgers) = play(
        state,
        400,
        vec![order(
            0,
            Command::Attack {
                units: vec![sapper],
                target: AttackTarget::Building(barricade),
                queue: false,
            },
        )],
    );
    let sapper = unit(&ledgers, 0, "sapper");
    assert!(sapper.dealt.buildings > 0, "{sapper:?}");
    assert_eq!(sapper.deaths, 1, "it blows itself up");
}

#[test]
fn direct_fire_splash_is_credited_to_its_shooter() {
    let scenario = field(
        0,
        &[
            (0, UnitKind::Breaker, 14, 6),
            (1, UnitKind::Harvester, 16, 6),
            (1, UnitKind::Harvester, 16, 7),
        ],
        &[],
    );
    let (_, ledgers) = play(scenario.build().unwrap(), 600, Vec::new());
    let breaker = unit(&ledgers, 0, "breaker");
    let harvesters = unit(&ledgers, 1, "harvester");
    assert_eq!(harvesters.deaths, 2, "{harvesters:?}");
    assert_eq!(ledgers[1].unattributed, 0, "splash lands on the shooter");
    assert_eq!(breaker.dealt.total(), harvesters.taken, "{breaker:?}");
}

#[test]
fn repair_is_credited_to_whoever_supplied_it() {
    let scenario = field(
        500,
        &[
            (0, UnitKind::Sentinel, 7, 6),
            (0, UnitKind::Sentinel, 14, 9),
            (0, UnitKind::Harvester, 15, 9),
        ],
        &[(0, BuildingKind::RepairBay, 5, 6)],
    );
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    for unit in value["units"].as_array_mut().unwrap() {
        if unit["kind"] == "sentinel" {
            unit["hp"] = serde_json::json!(20);
        }
    }
    let mut state: State = serde_json::from_value(value).unwrap();
    state.tick(&[]);
    let (welder, patient) = (unit_at(&state, 15, 9), unit_at(&state, 14, 9));
    let (_, ledgers) = play(
        state,
        1_200,
        vec![order(
            0,
            Command::RepairUnit {
                units: vec![welder],
                target: patient,
                queue: false,
            },
        )],
    );
    assert!(built(&ledgers, 0, "repair bay").repaired > 0);
    assert!(unit(&ledgers, 0, "harvester").repaired > 0);
}

#[test]
fn an_array_is_credited_with_a_hidden_charge_it_revealed() {
    let scenario = field(
        0,
        &[(0, UnitKind::Lancer, 12, 6)],
        &[
            (0, BuildingKind::Array, 12, 8),
            (1, BuildingKind::ScuttleCharge, 16, 6),
        ],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let lancer = unit_at(&state, 12, 6);
    let charge = building(&state, 1, BuildingKind::ScuttleCharge);
    let (_, ledgers) = play(
        state,
        600,
        vec![order(
            0,
            Command::Attack {
                units: vec![lancer],
                target: AttackTarget::Building(charge),
                queue: false,
            },
        )],
    );
    assert_eq!(built(&ledgers, 1, "scuttle charge").deaths, 1);
    assert_eq!(
        built(&ledgers, 0, "array").enabled,
        u64::from(BuildingKind::ScuttleCharge.invested_cost(0))
    );
}

#[test]
fn passive_income_matches_the_bank() {
    // A harvester keeps the seat off the recovery trickle, which the
    // ledger cannot credit.
    let scenario = field(
        0,
        &[(0, UnitKind::Harvester, 4, 8)],
        &[
            (0, BuildingKind::Reclaimer, 6, 6),
            (0, BuildingKind::Reclaimer, 8, 6),
        ],
    );
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    let reclaimer = value["buildings"]
        .as_array()
        .unwrap()
        .iter()
        .position(|building| building["kind"] == "reclaimer")
        .unwrap();
    value["buildings"][reclaimer]["tier"] = serde_json::json!(1);
    // The forged Refinery keeps its Reclaimer hull, short of its own
    // maximum, and the harvester stands by rather than spending on it.
    value["units"][0]["worker"]["idle_weld_off"] = serde_json::json!(true);
    let state: State = serde_json::from_value(value).unwrap();
    let before = state.players()[0].scrap;
    let (state, ledgers) = play(state, 3_000, Vec::new());
    let passive: u64 = ledgers[0]
        .buildings
        .values()
        .map(|totals| totals.passive)
        .sum();
    assert_eq!(passive, u64::from(state.players()[0].scrap - before));
    assert!(built(&ledgers, 0, "refinery").passive > built(&ledgers, 0, "reclaimer").passive);
    assert!(built(&ledgers, 0, "foundry").passive > 0, "the drip");
}

#[test]
fn a_surrendered_seat_s_reclaimers_earn_nothing_in_the_ledger() {
    let mut scenario = field(0, &[], &[(0, BuildingKind::Reclaimer, 6, 6)]);
    scenario.mode = ScenarioMode::Sandbox;
    let (_, ledgers) = play(
        scenario.build().unwrap(),
        3_000,
        vec![order(0, Command::Surrender)],
    );
    assert_eq!(built(&ledgers, 0, "reclaimer").passive, 0);
}

#[test]
fn a_crucible_smelts_nothing_in_the_ledger_from_the_tick_its_seat_concedes() {
    let mut scenario = field(0, &[], &[(0, BuildingKind::Crucible, 6, 6)]);
    scenario.mode = ScenarioMode::Sandbox;
    let state = staged(&scenario, |value| {
        let width = value["map"]["grid"]["width"].as_i64().unwrap();
        let cell = usize::try_from(8 * width + 9).unwrap();
        value["map"]["grid"]["cells"][cell]["wreck"] = serde_json::json!(40);
    });
    let (state, ledgers) = play(state, 400, vec![order(0, Command::Surrender)]);
    // Decay alone wears the wreck, at ticks 0 and 300.
    assert_eq!(state.map().wreck_at(TilePos::new(9, 8)), 40 - 2);
    assert_eq!(built(&ledgers, 0, "crucible").passive, 0);
}

#[test]
fn spending_is_recorded_by_category_and_phase() {
    let scenario = field(
        1_000,
        &[(0, UnitKind::Harvester, 6, 8)],
        &[
            (0, BuildingKind::Fabricator, 8, 4),
            (0, BuildingKind::Reclaimer, 12, 4),
        ],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let foundry = building(&state, 0, BuildingKind::Foundry);
    let reclaimer = building(&state, 0, BuildingKind::Reclaimer);
    let harvester = unit_at(&state, 6, 8);
    let (_, ledgers) = play(
        state,
        1_200,
        vec![
            order(
                0,
                Command::Train {
                    building: foundry,
                    kind: UnitKind::Sentinel,
                },
            ),
            order(
                0,
                Command::Build {
                    units: vec![harvester],
                    kind: BuildingKind::Turret,
                    anchor: TilePos::new(6, 10),
                    queue: false,
                    defer: false,
                },
            ),
            order(
                0,
                Command::UpgradeBuilding {
                    building: reclaimer,
                },
            ),
        ],
    );
    let spend = &ledgers[0].spend;
    assert_eq!(
        spend["army:sentinel"][0],
        u64::from(UnitKind::Sentinel.stats().cost)
    );
    assert_eq!(
        spend["defense:turret"][0],
        u64::from(BuildingKind::Turret.invested_cost(0))
    );
    assert_eq!(
        spend["upgrade:refinery"][0],
        u64::from(BuildingKind::Reclaimer.invested_cost(1))
            - u64::from(BuildingKind::Reclaimer.invested_cost(0))
    );
    let refinery = built(&ledgers, 0, "refinery");
    assert_eq!(refinery.built + refinery.starting, 1);
    assert_eq!(
        (refinery.taken, ledgers[0].unattributed),
        (0, 0),
        "an upgrade rebuilding the building is no one's damage"
    );
    assert!(built(&ledgers, 0, "foundry").produced > 0);
}

#[test]
fn net_worth_is_sampled_from_bodies_and_the_bank() {
    let scenario = field(250, &[(0, UnitKind::Sentinel, 10, 6)], &[]);
    let (state, ledgers) = play(scenario.build().unwrap(), 2 * WORTH_PERIOD, Vec::new());
    assert_eq!(ledgers[0].worth.len(), 2);
    let expected: u64 = snapshot(&state)
        .iter()
        .filter(|body| body.owner == 0)
        .map(|body| body.value * u64::from(body.hp) / u64::from(body.max_hp.max(1)))
        .sum::<u64>()
        + u64::from(state.players()[0].scrap);
    assert_eq!(ledgers[0].worth[1], expected);
    assert_eq!(worth_at(&ledgers[0], 1_500), Some(ledgers[0].worth[0]));
    assert_eq!(worth_at(&ledgers[0], 9_000), Some(ledgers[0].worth[1]));
    assert_eq!(worth_at(&ledgers[0], 500), None);
}

#[test]
fn worth_shares_average_each_pair_before_pooling() {
    let mut pairs = PairShares::new();
    pairs.insert(
        "a".into(),
        vec![[Some(600), None, None, None], [Some(400), None, None, None]],
    );
    pairs.insert("b".into(), vec![[Some(700), None, None, None]]);
    let shares = worth_shares(&pairs);
    assert_eq!(shares.len(), 1, "only ticks some pair reached");
    assert_eq!(shares[0].pairs, 2);
    assert!((shares[0].mean - 0.6).abs() < 1e-9);
    assert!(shares[0].interval.is_some());
    let ledgers = [
        SeatLedger {
            worth: vec![1, 1, 1, 1, 1, 300],
            ..SeatLedger::default()
        },
        SeatLedger {
            worth: vec![1, 1, 1, 1, 1, 100],
            ..SeatLedger::default()
        },
    ];
    let refs: Vec<&SeatLedger> = ledgers.iter().collect();
    assert_eq!(team_shares(&refs, &[0, 1], 0)[0], Some(750));
}

/// `scenario` built, with `edit` applied to its JSON form.
fn staged(scenario: &Scenario, edit: impl FnOnce(&mut serde_json::Value)) -> State {
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    edit(&mut value);
    serde_json::from_value(value).unwrap()
}

#[test]
fn a_shell_that_lands_after_its_gun_is_gone_is_still_its_guns() {
    let scenario = field(
        0,
        &[(0, UnitKind::Bombard, 8, 6), (0, UnitKind::Kestrel, 15, 6)],
        &[(1, BuildingKind::Barricade, 16, 6)],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let bombard = unit_at(&state, 8, 6);
    let barricade = building(&state, 1, BuildingKind::Barricade);
    let mut ledger = ImpactLedger::new(&state);
    let mut orders = vec![order(
        0,
        Command::Attack {
            units: vec![bombard],
            target: AttackTarget::Building(barricade),
            queue: false,
        },
    )];
    let mut fired = false;
    for _ in 0..600 {
        let report = state.tick(&std::mem::take(&mut orders));
        ledger.observe(&state, &report);
        if report
            .events
            .iter()
            .any(|event| matches!(event, Event::ShellLaunched { .. }))
        {
            fired = true;
            break;
        }
    }
    assert!(fired, "premise: the gun fires");
    let mut value = serde_json::to_value(&state).unwrap();
    value["units"]
        .as_array_mut()
        .unwrap()
        .retain(|unit| unit["kind"] != "bombard");
    let mut state: State = serde_json::from_value(value).unwrap();
    for _ in 0..200 {
        let report = state.tick(&[]);
        ledger.observe(&state, &report);
    }
    let ledgers = ledger.finish(&state);
    assert!(unit(&ledgers, 0, "bombard").dealt.buildings > 0);
    assert_eq!(ledgers[1].unattributed, 0);
}

#[test]
fn riders_count_toward_worth_and_die_to_whoever_downs_their_carrier() {
    let scenario = field(
        0,
        &[
            (0, UnitKind::Skyhook, 14, 6),
            (0, UnitKind::Sentinel, 4, 10),
        ],
        &[(1, BuildingKind::FlakTurret, 16, 6)],
    );
    let state = staged(&scenario, |value| {
        let units = value["units"].as_array_mut().unwrap();
        let rider = units
            .iter()
            .position(|unit| unit["kind"] == "sentinel")
            .unwrap();
        let rider = units.remove(rider);
        let skyhook = units
            .iter_mut()
            .find(|unit| unit["kind"] == "skyhook")
            .unwrap();
        skyhook["cargo"] = serde_json::json!([{
            "id": rider["id"],
            "kind": rider["kind"],
            "hp": rider["hp"],
            "cooldowns": rider["cooldowns"],
        }]);
    });
    let rider_value = u64::from(UnitKind::Sentinel.stats().cost);
    let ledger = ImpactLedger::new(&state);
    assert!(
        worth(&state, &ledger.bodies, 0) >= rider_value + u64::from(UnitKind::Skyhook.stats().cost),
        "the rider counts while aboard"
    );
    let (_, ledgers) = play(state, 1_200, Vec::new());
    let rider = unit(&ledgers, 0, "sentinel");
    assert_eq!((rider.deaths, rider.taken), (1, rider_value), "{rider:?}");
    assert_eq!(ledgers[0].unattributed, 0);
    assert!(built(&ledgers, 1, "flak turret").dealt.army >= rider_value);
}

#[test]
fn a_crucible_is_credited_with_the_wrecks_it_smelts() {
    let scenario = field(
        0,
        &[
            (0, UnitKind::Harvester, 4, 8),
            (0, UnitKind::Lancer, 10, 6),
            (0, UnitKind::Lancer, 10, 7),
            (1, UnitKind::Sentinel, 13, 6),
        ],
        &[(0, BuildingKind::Crucible, 9, 9)],
    );
    let state = scenario.build().unwrap();
    let before = state.players()[0].scrap;
    let (state, ledgers) = play(state, 1_200, Vec::new());
    let crucible = built(&ledgers, 0, "crucible");
    assert!(crucible.passive > 0, "{crucible:?}");
    let passive: u64 = ledgers[0]
        .buildings
        .values()
        .map(|totals| totals.passive)
        .sum();
    assert_eq!(passive, u64::from(state.players()[0].scrap - before));
}

#[test]
fn worth_runs_from_the_start_of_the_recording_to_its_end() {
    let scenario = field(250, &[(0, UnitKind::Sentinel, 10, 6)], &[]);
    let mut state = scenario.build().unwrap();
    for _ in 0..500 {
        state.tick(&[]);
    }
    let mut ledger = ImpactLedger::new(&state);
    for _ in 0..1_500 {
        let report = state.tick(&[]);
        ledger.observe(&state, &report);
    }
    let ledgers = ledger.finish(&state);
    let seat = &ledgers[0];
    assert_eq!((seat.start, seat.end, seat.worth.len()), (500, 2_000, 1));
    assert_eq!(worth_at(seat, 1_499), None, "before the first sample");
    assert_eq!(worth_at(seat, 1_500), Some(seat.worth[0]));
    let expected: u64 = snapshot(&state)
        .iter()
        .filter(|body| body.owner == 0)
        .map(|body| body.value * u64::from(body.hp) / u64::from(body.max_hp.max(1)))
        .sum::<u64>()
        + u64::from(state.players()[0].scrap);
    assert_eq!(seat.final_worth, expected);
    assert_eq!(
        worth_at(seat, 24_000),
        Some(expected),
        "a finished match keeps its end"
    );
    let sentinel = unit(&ledgers, 0, "sentinel");
    assert_eq!(sentinel.starting, 1);
}

#[test]
fn construction_does_not_hide_fire_on_a_site() {
    let scenario = field(
        500,
        &[
            (0, UnitKind::Harvester, 10, 8),
            (1, UnitKind::Sentinel, 16, 6),
        ],
        &[],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let harvester = unit_at(&state, 10, 8);
    let sentinel = unit_at(&state, 16, 6);
    let mut ledger = ImpactLedger::new(&state);
    let report = state.tick(&[order(
        0,
        Command::Build {
            units: vec![harvester],
            kind: BuildingKind::Turret,
            anchor: TilePos::new(13, 6),
            queue: false,
            defer: false,
        },
    )]);
    ledger.observe(&state, &report);
    let site = building(&state, 0, BuildingKind::Turret);
    let mut orders = vec![order(
        1,
        Command::Attack {
            units: vec![sentinel],
            target: AttackTarget::Building(site),
            queue: false,
        },
    )];
    let mut hits = 0_u64;
    for _ in 0..400 {
        let report = state.tick(&std::mem::take(&mut orders));
        hits += report
            .events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    Event::AttackHit { target: Some(Target::Building(id)), .. } if *id == site
                )
            })
            .count() as u64;
        ledger.observe(&state, &report);
    }
    let ledgers = ledger.finish(&state);
    let turret = BuildingKind::Turret.tier_stats(0);
    let damage = u64::from(UnitKind::Sentinel.stats().weapons[0].damage);
    let expected =
        hits * damage * u64::from(BuildingKind::Turret.invested_cost(0)) / u64::from(turret.max_hp);
    let dealt = unit(&ledgers, 1, "sentinel").dealt.buildings;
    assert!(hits > 0, "premise: the site is under fire");
    assert!(
        dealt.abs_diff(expected) <= 1,
        "{dealt} dealt, {expected} expected from {hits} hits"
    );
}

#[test]
fn salvage_is_no_ones_damage() {
    let scenario = field(
        0,
        &[(0, UnitKind::Harvester, 9, 6)],
        &[(0, BuildingKind::Turret, 10, 6)],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let harvester = unit_at(&state, 9, 6);
    let turret = building(&state, 0, BuildingKind::Turret);
    let (_, ledgers) = play(
        state,
        1_200,
        vec![order(
            0,
            Command::Salvage {
                units: vec![harvester],
                building: turret,
                queue: false,
            },
        )],
    );
    assert!(ledgers[0].refunds > 0, "premise: it was salvaged");
    assert_eq!(built(&ledgers, 0, "turret").taken, 0);
    assert_eq!(ledgers[0].unattributed, 0);
}

#[test]
fn a_retirement_is_recycling_not_damage_or_income() {
    let scenario = field(
        0,
        &[(0, UnitKind::Harvester, 9, 6)],
        &[(0, BuildingKind::Crucible, 10, 6)],
    );
    let mut state = staged(&scenario, |value| {
        value["units"][0]["worker"]["carrying"] = serde_json::json!(5);
    });
    state.tick(&[]);
    let harvester = unit_at(&state, 9, 6);
    let (state, ledgers) = play(
        state,
        200,
        vec![order(
            0,
            Command::Retire {
                units: vec![harvester],
                queue: false,
            },
        )],
    );
    assert!(state.unit(harvester).is_none(), "premise: it was retired");
    let refund = u64::from(aftermine_sim::stats::retire_refund(
        UnitKind::Harvester,
        UnitKind::Harvester.stats().max_hp,
    ));
    assert_eq!(ledgers[0].retired, refund);
    let worker = unit(&ledgers, 0, "harvester");
    assert_eq!((worker.taken, worker.deaths), (0, 0));
    assert_eq!(ledgers[0].unattributed, 0);
    assert_eq!(ledgers[0].refunds, 0, "building refunds stay separate");
    assert_eq!(
        built(&ledgers, 0, "crucible").received,
        5,
        "the Crucible received the load"
    );
}

#[test]
fn damage_on_the_tick_a_machine_retires_is_still_its_shooters() {
    let scenario = field(
        0,
        &[
            (0, UnitKind::Harvester, 9, 6),
            (1, UnitKind::Sentinel, 8, 4),
        ],
        &[(0, BuildingKind::Crucible, 10, 6)],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let (harvester, sentinel) = (unit_at(&state, 9, 6), unit_at(&state, 8, 4));
    let orders = || {
        vec![
            order(
                0,
                Command::Retire {
                    units: vec![harvester],
                    queue: false,
                },
            ),
            order(
                1,
                Command::Attack {
                    units: vec![sentinel],
                    target: AttackTarget::Unit(harvester),
                    queue: false,
                },
            ),
        ]
    };
    let hit = |report: &aftermine_sim::TickReport| {
        report.events.iter().any(|event| {
            matches!(event, Event::AttackHit { target: Some(Target::Unit(id)), .. } if *id == harvester)
        })
    };
    // A dry run finds the tick of the first hit; the real run then fills
    // the meter on that very tick.
    let mut dry = state.clone();
    let mut first = dry.tick(&orders());
    let mut ticks = 1;
    while !hit(&first) {
        first = dry.tick(&[]);
        ticks += 1;
    }
    assert!(
        ticks < aftermine_sim::stats::RULES.retire_ticks,
        "premise: hit early"
    );
    let mut ledger = ImpactLedger::new(&state);
    let mut pending = Some(orders());
    for tick in 1..=ticks {
        if tick == ticks {
            let mut value = serde_json::to_value(&state).unwrap();
            for unit in value["units"].as_array_mut().unwrap() {
                if unit["id"] == serde_json::json!(harvester) {
                    unit["progress"] =
                        serde_json::json!(aftermine_sim::stats::RULES.retire_ticks - 1);
                }
            }
            state = serde_json::from_value(value).unwrap();
        }
        let report = state.tick(&pending.take().unwrap_or_default());
        ledger.observe(&state, &report);
        if tick == ticks {
            assert!(hit(&report), "premise: the hit lands on the last tick");
            let hp = report
                .events
                .iter()
                .find_map(|event| match event {
                    Event::UnitRetired { unit, hp, .. } if *unit == harvester => Some(*hp),
                    _ => None,
                })
                .expect("premise: it retires on the hit tick");
            let ledgers = ledger.finish(&state);
            let stats = UnitKind::Harvester.stats();
            let lost = u64::from(stats.max_hp - hp);
            let expected = lost * u64::from(stats.cost) / u64::from(stats.max_hp);
            let taken = unit(&ledgers, 0, "harvester").taken;
            assert!(lost > 0, "premise: it was hurt");
            assert!(
                taken.abs_diff(expected) <= 1,
                "{taken} taken, {expected} expected"
            );
            assert_eq!(unit(&ledgers, 1, "sentinel").dealt.workers, taken);
            return;
        }
    }
}

#[test]
fn a_crash_is_credited_to_the_aircraft_that_fell() {
    // The block reaches well past the orbit, so the wreck falls among
    // Sentinels however they jostle while shooting.
    let mut units = vec![(0, UnitKind::Condor, 16, 6)];
    for y in 3..10 {
        for x in 8..21 {
            if (x, y) != (16, 6) {
                units.push((1, UnitKind::Sentinel, x, y));
            }
        }
    }
    let scenario = field(0, &units, &[(1, BuildingKind::FlakTurret, 22, 6)]);
    let (_, ledgers) = play(scenario.build().unwrap(), 1_200, Vec::new());
    let condor = unit(&ledgers, 0, "condor");
    assert_eq!(condor.deaths, 1, "premise: it is shot down");
    assert!(condor.dealt.army > 0, "{condor:?}");
    assert_eq!(ledgers[1].unattributed, 0);
}

#[test]
fn a_source_counts_once_per_victim_per_tick() {
    let scenario = field(
        0,
        &[(0, UnitKind::Sapper, 14, 6), (0, UnitKind::Sentinel, 14, 7)],
        &[(1, BuildingKind::Barricade, 16, 6)],
    );
    let state = scenario.build().unwrap();
    let mut ledger = ImpactLedger::new(&state);
    let (sapper, sentinel) = (unit_at(&state, 14, 6), unit_at(&state, 14, 7));
    let barricade = Key::Building(building(&state, 1, BuildingKind::Barricade));
    let source = |id| ledger.source(Key::Unit(id), None).unwrap();
    let mut sources = Sources::default();
    sources
        .aimed
        .insert(barricade, vec![source(sapper), source(sentinel)]);
    let at = find(&ledger.bodies, barricade).unwrap().tile;
    sources.splash.push((at, 2, source(sapper)));
    let before = ledger.bodies.clone();
    let target = *find(&before, barricade).unwrap();
    ledger.attribute(&before, &target, 100, false, &sources);
    let dealt = |id| ledger.records[&Key::Unit(id)].dealt.buildings;
    assert_eq!(
        dealt(sapper),
        dealt(sentinel),
        "the Sapper's blast is one hit"
    );
}

#[test]
fn crucibles_sharing_a_last_unit_of_wreck_do_not_both_smelt_it() {
    let scenario = field(
        0,
        &[],
        &[
            (0, BuildingKind::Crucible, 10, 6),
            (0, BuildingKind::Crucible, 14, 6),
        ],
    );
    let state = staged(&scenario, |value| {
        let width = value["map"]["grid"]["width"].as_i64().unwrap();
        let cell = usize::try_from(8 * width + 13).unwrap();
        value["map"]["grid"]["cells"][cell]["wreck"] = serde_json::json!(1);
    });
    assert_eq!(state.map().wreck_at(TilePos::new(13, 8)), 1);
    let smelting = smelters(&hearths(&state), &BTreeMap::new(), |_| false);
    assert_eq!(smelting.len(), 1, "{smelting:?}");
}

#[test]
fn construction_gain_follows_the_simulations_ramp() {
    let scenario = field(0, &[], &[(0, BuildingKind::Turret, 10, 6)]);
    let state = scenario.build().unwrap();
    let mut site = *snapshot(&state)
        .iter()
        .find(|body| matches!(body.building, Some((BuildingKind::Turret, ..))))
        .unwrap();
    site.building = Some((BuildingKind::Turret, 0, false));
    let ramp = site.max_hp - aftermine_sim::stats::site_start_hp(site.max_hp);
    let at = |progress: u32| Body { progress, ..site };
    assert_eq!(
        at(0).built_gain(&at(3)),
        None,
        "the first work sets the site up"
    );
    assert_eq!(
        at(10).built_gain(&at(12)),
        Some(ramp * 12 / site.build_ticks - ramp * 10 / site.build_ticks)
    );
    let built = Body {
        building: Some((BuildingKind::Turret, 0, true)),
        ..site
    };
    assert_eq!(built.built_gain(&built), Some(0));
}

#[test]
fn a_crucible_and_a_worker_sharing_wreck_are_credited_what_the_bank_received() {
    // On a smelting tick workers strip wreck before the Crucible feeds, so a
    // worker taking the last reachable unit leaves the Crucible nothing.
    // Each (order delay, wreck) layout here lands a pulse on such a tick.
    for (delay, amount) in [(4, 6), (14, 5), (24, 4), (34, 8)] {
        let scenario = field(
            0,
            &[(0, UnitKind::Harvester, 5, 9)],
            &[(0, BuildingKind::Crucible, 8, 6)],
        );
        let mut state = staged(&scenario, |value| {
            let width = value["map"]["grid"]["width"].as_i64().unwrap();
            let cell = usize::try_from(9 * width + 11).unwrap();
            value["map"]["grid"]["cells"][cell]["wreck"] = serde_json::json!(amount);
        });
        let worker = unit_at(&state, 5, 9);
        let before = state.players()[0].scrap;
        let mut ledger = ImpactLedger::new(&state);
        for tick in 0..1_200 {
            let orders = if tick == delay {
                vec![order(
                    0,
                    Command::Harvest {
                        units: vec![worker],
                        node: TilePos::new(11, 9),
                        queue: false,
                    },
                )]
            } else {
                Vec::new()
            };
            let report = state.tick(&orders);
            ledger.observe(&state, &report);
        }
        let ledgers = ledger.finish(&state);
        let passive: u64 = ledgers[0]
            .buildings
            .values()
            .map(|totals| totals.passive)
            .sum();
        let harvested = unit(&ledgers, 0, "harvester").harvested;
        assert!(
            harvested > 0,
            "premise: the worker salvages ({delay}, {amount})"
        );
        assert_eq!(
            passive + harvested,
            u64::from(state.players()[0].scrap - before),
            "layout ({delay}, {amount})"
        );
    }
}

#[test]
fn an_extractor_destroyed_on_its_payout_tick_is_still_credited_that_payout() {
    // The simulation pays Extractors before the tick's combat, so one that
    // falls on a payout tick has already paid.
    let mut on_payout = false;
    // Wardens of each count and start fell it on different ticks; stop at the
    // first layout that lands on a payout tick.
    let layouts = (1..=5).flat_map(|attackers| (16..=19).map(move |x| (attackers, x)));
    for (attackers, x) in layouts {
        if on_payout {
            break;
        }
        let mut scenario = field(
            0,
            &(0..attackers)
                .map(|row| (1, UnitKind::Warden, x, 4 + row))
                .chain([(0, UnitKind::Harvester, 4, 9)])
                .collect::<Vec<_>>(),
            &[(0, BuildingKind::Extractor, 14, 6)],
        );
        let mut row: Vec<char> = scenario.map[6].chars().collect();
        row[14] = 'E';
        scenario.map[6] = row.into_iter().collect();
        let mut state = scenario.build().unwrap();
        let before = state.players()[0].scrap;
        let mut ledger = ImpactLedger::new(&state);
        let mut fell = None;
        for _ in 0..1_200 {
            let report = state.tick(&[]);
            if report.events.iter().any(
                |event| matches!(event, Event::BuildingDestroyed { player, .. } if player.0 == 0),
            ) {
                fell = Some(report.tick);
            }
            ledger.observe(&state, &report);
        }
        let fell = fell.expect("premise: the Extractor falls");
        on_payout |=
            (fell + 1).is_multiple_of(aftermine_sim::stats::RULES.extractor_remote_yield.1);
        let ledgers = ledger.finish(&state);
        let passive: u64 = ledgers[0]
            .buildings
            .values()
            .map(|totals| totals.passive)
            .sum();
        assert_eq!(
            passive,
            u64::from(state.players()[0].scrap - before),
            "{attackers} attackers at x {x}, fell on {fell}"
        );
    }
    assert!(on_payout, "premise: some layout falls on a payout tick");
}

#[test]
fn workers_sharing_a_tile_strip_what_exceeds_its_field_scrap() {
    // Two workers dig a tile's last field scrap on one tick: between them
    // they picked up one more than the field gave, so one is wreck.
    let scenario = field(
        0,
        &[
            (0, UnitKind::Harvester, 7, 8),
            (0, UnitKind::Harvester, 9, 8),
        ],
        &[],
    );
    let node = TilePos::new(8, 8);
    let start = staged(&scenario, |value| {
        let width = value["map"]["grid"]["width"].as_i64().unwrap();
        let cell = usize::try_from(8 * width + 8).unwrap();
        value["map"]["grid"]["cells"][cell]["scrap"] = serde_json::json!(1);
        value["map"]["grid"]["cells"][cell]["wreck"] = serde_json::json!(5);
    });
    let dug = staged(&scenario, |value| {
        let width = value["map"]["grid"]["width"].as_i64().unwrap();
        let cell = usize::try_from(8 * width + 8).unwrap();
        value["map"]["grid"]["cells"][cell]["wreck"] = serde_json::json!(4);
        for unit in value["units"].as_array_mut().unwrap() {
            if unit["kind"] == "harvester" {
                unit["worker"]["carrying"] = serde_json::json!(1);
            }
        }
    });
    let low = unit_at(&start, 7, 8);
    let high = unit_at(&start, 9, 8);
    assert!(low < high);
    let mut ledger = ImpactLedger::new(&start);
    for id in [low, high] {
        ledger.working.insert(id, node);
    }
    ledger.field_scrap.insert(node, 1);
    let stripped = ledger.load(&dug);
    assert_eq!(stripped, BTreeMap::from([(node, 1)]));
    for id in [low, high] {
        assert_eq!(ledger.cargo[&id], 1);
    }
}

#[test]
fn a_reclaimer_whose_upgrade_starts_on_its_payout_tick_earns_nothing_that_tick() {
    // Commands run before the tick's income, and an upgrade takes the
    // building out of service at once.
    let scenario = field(
        1_000,
        &[(0, UnitKind::Harvester, 6, 8)],
        &[
            (0, BuildingKind::Fabricator, 8, 4),
            (0, BuildingKind::Reclaimer, 12, 4),
        ],
    );
    let mut state = scenario.build().unwrap();
    let reclaimer = building(&state, 0, BuildingKind::Reclaimer);
    let before = state.players()[0].scrap;
    let mut ledger = ImpactLedger::new(&state);
    for tick in 0..300 {
        let orders = if tick == 2 * RULES.reclaimer_period {
            vec![order(
                0,
                Command::UpgradeBuilding {
                    building: reclaimer,
                },
            )]
        } else {
            Vec::new()
        };
        let report = state.tick(&orders);
        ledger.observe(&state, &report);
    }
    assert_eq!(
        state.building(reclaimer).unwrap().tier,
        1,
        "premise: the upgrade began"
    );
    let ledgers = ledger.finish(&state);
    let passive: u64 = ledgers[0]
        .buildings
        .values()
        .map(|totals| totals.passive)
        .sum();
    let spent: u64 = ledgers[0].spend.values().flatten().sum();
    assert_eq!(
        passive + u64::from(before),
        u64::from(state.players()[0].scrap) + spent
    );
}

#[test]
fn a_deep_bore_refit_starting_on_its_payout_tick_earns_nothing_that_tick() {
    // The Extractor sits three tiles from seat zero's home Foundry, so it
    // is supported and pays every 20 ticks.
    let mut scenario = field(
        1_000,
        &[(0, UnitKind::Harvester, 6, 8)],
        &[
            (0, BuildingKind::Extractor, 6, 4),
            (0, BuildingKind::Crucible, 10, 4),
        ],
    );
    let mut row: Vec<char> = scenario.map[4].chars().collect();
    row[6] = 'E';
    scenario.map[4] = row.into_iter().collect();
    let mut state = scenario.build().unwrap();
    let extractor = building(&state, 0, BuildingKind::Extractor);
    let (_, period) = state.extractor_income(extractor).unwrap().yield_cadence();
    let before = state.players()[0].scrap;
    let mut ledger = ImpactLedger::new(&state);
    for tick in 0..1_200 {
        let orders = if tick + 1 == 2 * period {
            vec![order(
                0,
                Command::UpgradeBuilding {
                    building: extractor,
                },
            )]
        } else {
            Vec::new()
        };
        let report = state.tick(&orders);
        ledger.observe(&state, &report);
    }
    assert!(
        state.building(extractor).unwrap().built(),
        "premise: the Deep Bore finished"
    );
    let ledgers = ledger.finish(&state);
    let passive: u64 = ledgers[0]
        .buildings
        .values()
        .map(|totals| totals.passive)
        .sum();
    let spent: u64 = ledgers[0].spend.values().flatten().sum();
    assert_eq!(
        passive + u64::from(before),
        u64::from(state.players()[0].scrap) + spent
    );
    assert!(built(&ledgers, 0, "deep bore").passive > 0);
}

/// Plays `state` for `ticks` with `orders` keyed by tick and checks the
/// ledger balances the bank: everything paid in and refunded is spent or
/// still held.
fn balanced(
    mut state: State,
    ticks: u64,
    orders: &BTreeMap<u64, Vec<PlayerCommand>>,
) -> (State, BTreeMap<Key, Record>) {
    let before = state.players()[0].scrap;
    let mut ledger = ImpactLedger::new(&state);
    for tick in 0..ticks {
        let report = state.tick(orders.get(&tick).map_or(&[][..], Vec::as_slice));
        ledger.observe(&state, &report);
    }
    let records = ledger.records.clone();
    let ledgers = ledger.finish(&state);
    let passive: u64 = ledgers[0]
        .buildings
        .values()
        .map(|totals| totals.passive)
        .sum();
    let spent: u64 = ledgers[0].spend.values().flatten().sum();
    assert_eq!(
        passive + ledgers[0].refunds + u64::from(before),
        u64::from(state.players()[0].scrap) + spent,
        "{orders:?}"
    );
    (state, records)
}

#[test]
fn a_cancelled_upgrade_nets_out_of_the_ledger_however_it_falls() {
    let scenario = field(
        1_000,
        &[(0, UnitKind::Harvester, 6, 8)],
        &[
            (0, BuildingKind::Fabricator, 8, 4),
            (0, BuildingKind::Reclaimer, 12, 4),
        ],
    );
    let state = scenario.build().unwrap();
    let reclaimer = building(&state, 0, BuildingKind::Reclaimer);
    let (up, off) = (
        order(
            0,
            Command::UpgradeBuilding {
                building: reclaimer,
            },
        ),
        order(
            0,
            Command::Cancel {
                building: reclaimer,
            },
        ),
    );
    let payday = 2 * RULES.reclaimer_period;
    // Bought and called off between snapshots; called off on a payday
    // after a snapshot saw it bought; and called off, bought again and
    // called off once more.
    let schedules = [
        vec![(payday, vec![up.clone(), off.clone()])],
        vec![(payday - 5, vec![up.clone()]), (payday, vec![off.clone()])],
        vec![
            (payday - 5, vec![up.clone()]),
            (payday, vec![off.clone(), up.clone()]),
            (payday + RULES.reclaimer_period, vec![off.clone()]),
        ],
    ];
    for schedule in schedules {
        let orders: BTreeMap<u64, Vec<PlayerCommand>> = schedule.into_iter().collect();
        let (state, records) = balanced(state.clone(), 300, &orders);
        let works = state.building(reclaimer).unwrap();
        assert!(works.built() && works.tier == 0, "premise: {orders:?}");
        assert_eq!(
            records[&Key::Building(reclaimer)].paid,
            u64::from(BuildingKind::Reclaimer.invested_cost(0)),
            "{orders:?}"
        );
    }
}

#[test]
fn a_deep_bore_refit_cancelled_on_its_payout_tick_is_paid_that_tick() {
    let mut scenario = field(
        1_000,
        &[(0, UnitKind::Harvester, 6, 8)],
        &[
            (0, BuildingKind::Extractor, 6, 4),
            (0, BuildingKind::Crucible, 10, 4),
        ],
    );
    let mut row: Vec<char> = scenario.map[4].chars().collect();
    row[6] = 'E';
    scenario.map[4] = row.into_iter().collect();
    let state = scenario.build().unwrap();
    let extractor = building(&state, 0, BuildingKind::Extractor);
    let (_, period) = state.extractor_income(extractor).unwrap().yield_cadence();
    let payday = 3 * period - 1;
    let orders = BTreeMap::from([
        (
            payday - 10,
            vec![order(
                0,
                Command::UpgradeBuilding {
                    building: extractor,
                },
            )],
        ),
        (
            payday,
            vec![order(
                0,
                Command::Cancel {
                    building: extractor,
                },
            )],
        ),
    ]);
    let (state, _) = balanced(state, 600, &orders);
    assert!(
        state.extractor_income(extractor).is_some(),
        "premise: the Extractor mines again"
    );
}

#[test]
fn a_hit_landing_as_an_upgrade_is_cancelled_is_damage_to_the_old_rung() {
    let scenario = field(
        1_000,
        &[(1, UnitKind::Sentinel, 15, 4)],
        &[
            (0, BuildingKind::Fabricator, 6, 4),
            (0, BuildingKind::Turret, 12, 4),
        ],
    );
    let mut state = scenario.build().unwrap();
    let turret = building(&state, 0, BuildingKind::Turret);
    let sentinel = unit_at(&state, 15, 4);
    let mut ledger = ImpactLedger::new(&state);
    let report = state.tick(&[
        order(0, Command::UpgradeBuilding { building: turret }),
        order(
            1,
            Command::Attack {
                units: vec![sentinel],
                target: AttackTarget::Building(turret),
                queue: false,
            },
        ),
    ]);
    ledger.observe(&state, &report);
    let hit = |report: &aftermine_sim::TickReport| {
        report.events.iter().any(|event| {
            matches!(event, Event::AttackHit { target: Some(Target::Building(id)), .. } if *id == turret)
        })
    };
    // A dry run finds the next tick a round lands; the cancel goes there.
    let mut dry = state.clone();
    let landing = (0..200)
        .position(|_| hit(&dry.tick(&[])))
        .expect("premise: the Sentinel hits the Turret");
    for _ in 0..landing {
        let report = state.tick(&[]);
        ledger.observe(&state, &report);
    }
    let taken = ledger.records[&Key::Building(turret)].taken;
    let report = state.tick(&[order(0, Command::Cancel { building: turret })]);
    ledger.observe(&state, &report);
    assert!(hit(&report), "premise: the round lands on the cancel tick");
    let restored = report
        .events
        .iter()
        .find_map(|event| match event {
            Event::UpgradeCancelled { hp, .. } => Some(*hp),
            _ => None,
        })
        .expect("premise: the upgrade was cancelled");
    let works = state.building(turret).unwrap();
    let lost = u64::from(restored - works.hp);
    assert!(lost > 0, "premise: the round did damage");
    assert_eq!(
        ledger.records[&Key::Building(turret)].taken - taken,
        lost * u64::from(BuildingKind::Turret.invested_cost(0)) * MILLI
            / u64::from(works.stats().max_hp)
    );
}

#[test]
fn a_shell_shot_down_is_counted_for_its_defender_and_deals_nothing() {
    let scenario = field(
        0,
        &[
            (0, UnitKind::Bombard, 8, 6),
            (0, UnitKind::Kestrel, 15, 6),
            (1, UnitKind::Mantle, 16, 8),
        ],
        &[(1, BuildingKind::Barricade, 16, 6)],
    );
    let mut state = scenario.build().unwrap();
    state.tick(&[]);
    let bombard = unit_at(&state, 8, 6);
    let barricade = building(&state, 1, BuildingKind::Barricade);
    let (_, ledgers) = play(
        state,
        600,
        vec![order(
            0,
            Command::Attack {
                units: vec![bombard],
                target: AttackTarget::Building(barricade),
                queue: false,
            },
        )],
    );
    assert!(unit(&ledgers, 1, "mantle").intercepted > 0);
    assert_eq!(unit(&ledgers, 0, "bombard").dealt.total(), 0);
}

/// West orders a warhead, launches it at East's Crucible once it is
/// loaded, and the match plays on until it has flown; East holds a Lattice
/// and the radar to track the strike while `defended`.
fn strike(defended: bool) -> Vec<SeatLedger> {
    strike_from(defended, None)
}

/// [`strike`], with the ledger started afresh `resume` ticks after the
/// launch order, as a recording from a checkpoint would start.
fn strike_from(defended: bool, resume: Option<u64>) -> Vec<SeatLedger> {
    let mut buildings = vec![
        (0, BuildingKind::Spire, 4, 6),
        (1, BuildingKind::Crucible, 24, 6),
    ];
    if defended {
        buildings.extend([
            (1, BuildingKind::Lattice, 22, 8),
            (1, BuildingKind::Array, 14, 2),
        ]);
    }
    let mut state = field(2000, &[], &buildings).build().unwrap();
    let spire = building(&state, 0, BuildingKind::Spire);
    let mut ledger = ImpactLedger::new(&state);
    let round = u64::from(BuildingKind::Spire.magazine().unwrap().round_ticks);
    for tick in 0..round + 400 {
        let orders = match tick {
            0 => vec![order(0, Command::OrderRound { building: spire })],
            t if t == round + 5 => vec![order(
                0,
                Command::Launch {
                    building: spire,
                    target: TilePos::new(24, 6),
                },
            )],
            _ => Vec::new(),
        };
        if resume.is_some_and(|resume| tick == round + 5 + resume) {
            assert!(!state.warheads().is_empty(), "the warhead is in flight");
            ledger = ImpactLedger::new(&state);
        }
        let report = state.tick(&orders);
        ledger.observe(&state, &report);
    }
    ledger.finish(&state)
}

#[test]
fn a_warhead_is_credited_to_its_spire_and_a_stop_to_its_lattice() {
    let open = strike(false);
    let spire = built(&open, 0, "spire");
    assert_eq!((spire.fired, spire.landed), (1, 1));
    assert!(spire.dealt.buildings > 0, "the burst is the Spire's damage");
    let cost = |kind: BuildingKind| u64::from(kind.base_stats().construction.cost);
    let round = u64::from(BuildingKind::Spire.magazine().unwrap().round_cost);
    assert_eq!(
        spire.paid,
        cost(BuildingKind::Spire) + round,
        "its round is part of its price"
    );

    let defended = strike(true);
    let spire = built(&defended, 0, "spire");
    assert_eq!((spire.fired, spire.landed), (1, 0));
    assert_eq!(spire.dealt.total(), 0);
    assert_eq!(built(&defended, 1, "lattice").intercepted, 1);
}

#[test]
fn a_warhead_already_in_flight_when_the_record_starts_is_its_spires() {
    let resumed = strike_from(false, Some(40));
    let spire = built(&resumed, 0, "spire");
    assert_eq!(
        (spire.fired, spire.landed),
        (0, 1),
        "launched before the record, landed in it"
    );
    assert!(spire.dealt.buildings > 0);
}

#[test]
fn a_lattice_is_defense_spending() {
    assert_eq!(category(BuildingKind::Lattice), "defense");
}

#[test]
fn a_drone_fights_and_pays_as_part_of_its_host() {
    let scenario = field(
        0,
        &[(0, UnitKind::Roc, 10, 6), (1, UnitKind::Skyhook, 14, 6)],
        &[],
    );
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    value["units"][0]["bay"]["docked"] = 6.into();
    let state: State = serde_json::from_value(value).unwrap();
    let (_, ledgers) = play(state, 300, Vec::new());
    let skyhook = unit(&ledgers, 1, "skyhook");
    assert!(skyhook.taken > 0, "premise: the drones fought: {skyhook:?}");
    assert_eq!(unit(&ledgers, 0, "drone"), KindLedger::default());
    let roc = unit(&ledgers, 0, "roc");
    assert!(
        roc.dealt.total() > 0,
        "the Roc owns its drones' fire: {roc:?}"
    );
    assert_eq!(
        (roc.starting, roc.built),
        (1, 0),
        "launching drones builds nothing"
    );
}

#[test]
fn a_bay_bills_its_host_for_the_drones_it_finishes() {
    let scenario = field(0, &[(0, UnitKind::Roc, 10, 6)], &[]);
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    value["units"][0]["bay"]["docked"] = 0.into();
    value["units"][0]["bay"]["ordered"] = 2.into();
    let state: State = serde_json::from_value(value).unwrap();
    let bay = UnitKind::Roc.stats().bay.unwrap();
    let (state, ledgers) = play(state, 2 * u64::from(bay.build_ticks) + 10, Vec::new());
    assert_eq!(
        state.units()[0].bay.unwrap().docked,
        2,
        "premise: both built"
    );
    let drones = 2 * u64::from(bay.cost);
    assert_eq!(
        unit(&ledgers, 0, "roc").paid,
        u64::from(UnitKind::Roc.stats().cost) + drones
    );
    assert_eq!(ledgers[0].spend["drone"].iter().sum::<u64>(), drones);
}

#[test]
fn launching_drones_changes_no_worth() {
    let scenario = field(
        0,
        &[(0, UnitKind::Roc, 10, 6), (1, UnitKind::Skyhook, 14, 6)],
        &[],
    );
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    value["units"][0]["bay"]["docked"] = 6.into();
    let mut state: State = serde_json::from_value(value).unwrap();
    let bodies =
        |state: &State| worth(state, &snapshot(state), 0) - u64::from(state.players()[0].scrap);
    loop {
        let docked = bodies(&state);
        state.tick(&[]);
        if state.units().iter().any(|u| u.host.is_some()) {
            assert_eq!(
                bodies(&state),
                docked,
                "the launched drones are still the Roc's bay"
            );
            return;
        }
    }
}
