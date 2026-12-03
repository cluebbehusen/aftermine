//! In-place building upgrades: the tier ladder. An upgrade charges its
//! full price, takes the works offline as a site on the new tier's row,
//! rebuilds itself on a deterministic timer, and stands back up with the
//! new tier's numbers. Workers cannot pause or accelerate that timer, a
//! cancel steps the works back to the rung it left for the full price, and
//! the deepest rungs sit behind the Crucible.

use crate::common;
use common::{CommandExt, building_id, cmd, orders, players};

use aftermine_sim::command::RejectReason;
use aftermine_sim::scenario::{BuildingSpec, ScenarioMode, UnitSpec};
use aftermine_sim::stats::{BuildingKind, RECLAIMER_PERIOD, SITE_DECAY_PERIOD};
use aftermine_sim::{Command, Event, PlayerCommand, PlayerId, Scenario, State, UnitKind};
use chassis::grid::TilePos;

/// Seat 0 with a Fabricator, a Turret, and a harvester crew — the
/// Reclaimer joins only where its income cannot smudge exact-bank math.
fn arena(scrap: u32, crucible: bool, reclaimer: bool) -> Scenario {
    let mut buildings = vec![
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Fabricator,
            x: 2,
            y: 5,
        },
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Turret,
            x: 8,
            y: 3,
        },
    ];
    if reclaimer {
        buildings.push(common::building(0, BuildingKind::Reclaimer, 6, 6));
    }
    if crucible {
        buildings.push(common::building(0, BuildingKind::Crucible, 11, 5));
    }
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "upgrade-arena".into(),
        map: vec![
            "####################".into(),
            "#1.................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#..................#".into(),
            "#...............2..#".into(),
            "#..................#".into(),
            "####################".into(),
        ],
        players: players(scrap),
        units: vec![
            UnitSpec {
                player: 0,
                kind: UnitKind::Harvester,
                x: 6,
                y: 3,
            },
            UnitSpec {
                player: 0,
                kind: UnitKind::Harvester,
                x: 5,
                y: 6,
            },
        ],
        buildings,
        meta: None,
    }
}

fn upgrade(building: aftermine_sim::BuildingId) -> PlayerCommand {
    cmd(0, Command::UpgradeBuilding { building })
}

fn find(state: &State, kind: BuildingKind) -> aftermine_sim::BuildingId {
    building_id(state, |b| b.kind == kind)
}

fn run_until_built(state: &mut State, building: aftermine_sim::BuildingId, cap: u64) {
    for _ in 0..cap {
        state.tick(&[]);
        if state
            .building(building)
            .is_some_and(aftermine_sim::Building::built)
        {
            return;
        }
    }
    panic!("the upgrade never completed within {cap} ticks");
}

#[test]
fn a_self_upgrade_uses_the_exact_timer_without_workers() {
    let mut scenario = arena(2_000, false, false);
    scenario.units.clear();
    let mut state = scenario.build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let ticks = BuildingKind::Turret
        .upgrade_from(0)
        .expect("the Heavy Turret rung exists")
        .build_ticks;

    let report = state.tick(&[upgrade(turret)]);
    assert!(report.events.iter().all(
        |event| !matches!(event, Event::BuildingCompleted { building, .. } if *building == turret)
    ));
    assert_eq!(
        state
            .building(turret)
            .unwrap()
            .construction_progress()
            .unwrap_or(0),
        1
    );
    for expected in 2..ticks {
        let report = state.tick(&[]);
        let building = state.building(turret).unwrap();
        assert!(!building.built(), "the works stood one tick too soon");
        assert_eq!(building.construction_progress().unwrap_or(0), expected);
        assert!(report.events.iter().all(
            |event| !matches!(event, Event::BuildingCompleted { building, .. } if *building == turret)
        ));
    }

    let report = state.tick(&[]);
    let building = state.building(turret).unwrap();
    assert!(building.built());
    assert!(report.events.iter().any(|event| matches!(
        event,
        Event::BuildingCompleted { building, tier: 1, .. } if *building == turret
    )));
}

#[test]
fn buying_an_upgrade_does_not_touch_worker_programs() {
    let mut state = arena(2_000, false, false).build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let worker = state.units()[0].id;
    state.tick(&[
        cmd(0, orders::run([worker], TilePos::new(4, 3))),
        cmd(0, orders::run([worker], TilePos::new(4, 6)).queued()),
    ]);
    assert!(
        !state.unit(worker).unwrap().queue.is_empty(),
        "premise: the worker carries active and queued work"
    );
    let mut control = state.clone();

    state.tick(&[upgrade(turret)]);
    control.tick(&[]);

    assert_eq!(
        state.units(),
        control.units(),
        "the purchase must not draft, clear, reroute, or advance a worker"
    );
}

#[test]
fn workers_cannot_join_or_accelerate_a_self_upgrade() {
    let mut state = arena(2_000, false, false).build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let worker = state.units()[0].id;
    let target = state.building(turret).unwrap();
    let (kind, anchor) = (target.kind, target.anchor);
    state.tick(&[upgrade(turret)]);
    let mut control = state.clone();

    let report = state.tick(&[cmd(0, orders::build([worker], kind, anchor))]);
    control.tick(&[]);

    assert!(report.events.iter().any(|event| matches!(
        event,
        Event::CommandRejected {
            reason: RejectReason::BadSite,
            ..
        }
    )));
    assert_eq!(state.building(turret), control.building(turret));
    assert_eq!(state.units(), control.units());
}

#[test]
fn a_stale_builder_order_cannot_speed_up_the_next_tier() {
    let mut scenario = arena(2_000, false, false);
    scenario
        .buildings
        .retain(|building| building.kind != BuildingKind::Turret);
    let mut state = scenario.build().unwrap();
    let worker = state.units()[0].id;
    let anchor = TilePos::new(8, 3);
    state.tick(&[cmd(
        0,
        orders::build([worker], BuildingKind::Turret, anchor),
    )]);
    let turret = find(&state, BuildingKind::Turret);
    run_until_built(&mut state, turret, 2_000);
    assert_eq!(
        state.unit(worker).unwrap().order,
        aftermine_sim::Order::Build { site: turret },
        "the builder observes completion on its next brain tick"
    );

    state.tick(&[upgrade(turret)]);

    assert_eq!(
        state
            .building(turret)
            .unwrap()
            .construction_progress()
            .unwrap_or(0),
        1,
        "only the building's automatic clock advances"
    );
    assert_ne!(
        state.unit(worker).unwrap().order,
        aftermine_sim::Order::Build { site: turret },
        "the stale ordinary-site job is finished, not an upgrade crew"
    );
}

#[test]
fn the_ladder_lifts_and_the_numbers_follow() {
    let mut state = arena(2_000, true, false).build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let base = BuildingKind::Turret.base_stats();
    let rises = |state: &State| {
        let stats = state.building(turret).unwrap().stats();
        stats.max_hp > base.max_hp && stats.weapons[0].damage > base.weapons[0].damage
    };

    let bank = state.player(PlayerId(0)).scrap;
    let heavy = BuildingKind::Turret.upgrade_from(0).unwrap();
    state.tick(&[upgrade(turret)]);
    assert_eq!(
        state.player(PlayerId(0)).scrap,
        bank - heavy.cost,
        "the upgrade charges its full price on commitment"
    );
    {
        let b = state.building(turret).unwrap();
        assert!(!b.built(), "the works goes offline as a site");
        assert_eq!(b.tier, 1, "the tier bumps at commitment");
    }
    run_until_built(&mut state, turret, 2_000);
    {
        let b = state.building(turret).unwrap();
        assert!(
            rises(&state),
            "the heavy turret outlasts and outguns the base"
        );
        assert_eq!(b.hp, b.stats().max_hp, "the ramp tops out at the new max");
    }

    // The second rung: Bulwark, behind the Crucible (present here).
    state.tick(&[upgrade(turret)]);
    run_until_built(&mut state, turret, 3_000);
    let b = state.building(turret).unwrap();
    assert_eq!(b.tier, 2);
    assert!(rises(&state), "the bulwark outlasts and outguns the base");
    assert_eq!(b.kind.tier_name(b.tier), "bulwark");
}

#[test]
fn the_deepest_rung_waits_for_the_crucible() {
    let mut state = arena(2_000, false, false).build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    state.tick(&[upgrade(turret)]);
    run_until_built(&mut state, turret, 2_000);

    let report = state.tick(&[upgrade(turret)]);
    assert!(
        report.events.iter().any(|e| matches!(
            e,
            Event::CommandRejected {
                reason: RejectReason::MissingPrerequisite,
                ..
            }
        )),
        "the Bulwark waits for the Crucible"
    );
    assert_eq!(state.building(turret).unwrap().tier, 1, "nothing moved");
}

#[test]
fn the_bastion_ladder_starts_behind_the_fabricator() {
    let build = |state: &State| {
        let builder = state.units()[0].id;
        cmd(
            0,
            orders::build([builder], BuildingKind::Bastion, TilePos::new(11, 2)),
        )
    };
    let mut bare = arena(1_000, false, false);
    bare.buildings
        .retain(|building| building.kind != BuildingKind::Fabricator);
    let mut bare = bare.build().unwrap();
    let report = bare.tick(&[build(&bare)]);
    assert!(
        report.events.iter().any(|e| matches!(
            e,
            Event::CommandRejected {
                reason: RejectReason::MissingPrerequisite,
                ..
            }
        )),
        "the Bastion waits for the Fabricator"
    );
    assert_eq!(bare.player(PlayerId(0)).scrap, 1_000, "nothing was charged");

    let mut teched = arena(1_000, false, false).build().unwrap();
    teched.tick(&[build(&teched)]);
    assert_eq!(
        teched.player(PlayerId(0)).scrap,
        1_000 - BuildingKind::Bastion.base_stats().construction.cost
    );
}

#[test]
fn the_citadel_waits_for_the_crucible_and_reaches_further() {
    for crucible in [false, true] {
        let mut scenario = arena(2_000, crucible, false);
        scenario
            .buildings
            .push(common::building(0, BuildingKind::Bastion, 15, 2));
        let mut state = scenario.build().unwrap();
        let bastion = find(&state, BuildingKind::Bastion);
        let bank = state.player(PlayerId(0)).scrap;
        let report = state.tick(&[upgrade(bastion)]);
        if !crucible {
            assert!(
                report.events.iter().any(|e| matches!(
                    e,
                    Event::CommandRejected {
                        reason: RejectReason::MissingPrerequisite,
                        ..
                    }
                )),
                "the Citadel waits for the Crucible"
            );
            assert_eq!(state.building(bastion).unwrap().tier, 0, "nothing moved");
            continue;
        }
        let citadel = BuildingKind::Bastion.upgrade_from(0).unwrap();
        assert_eq!(state.player(PlayerId(0)).scrap, bank - citadel.cost);
        assert!(
            !state.building(bastion).unwrap().built(),
            "offline for the refit"
        );
        run_until_built(&mut state, bastion, u64::from(citadel.build_ticks) + 10);
        let b = state.building(bastion).unwrap();
        assert_eq!(b.kind.tier_name(b.tier), "citadel");
        assert_eq!(b.hp, b.stats().max_hp);
        assert!(
            b.stats().weapons[0].range > BuildingKind::Bastion.base_stats().weapons[0].range,
            "the Citadel reaches further"
        );
    }
}

#[test]
fn upgrades_refuse_the_broke_and_the_topped_out() {
    let mut state = arena(60, true, false).build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let fabricator = find(&state, BuildingKind::Fabricator);

    // Too poor for the 150-scrap Heavy Turret.
    let report = state.tick(&[upgrade(turret)]);
    assert!(report.events.iter().any(|e| matches!(
        e,
        Event::CommandRejected {
            reason: RejectReason::NotEnoughScrap,
            ..
        }
    )));

    // A kind with no ladder refuses as an invalid target.
    let report = state.tick(&[upgrade(fabricator)]);
    assert!(report.events.iter().any(|e| matches!(
        e,
        Event::CommandRejected {
            reason: RejectReason::InvalidTarget,
            ..
        }
    )));
}

/// `state` with building `id` standing at `hp`, as a staged premise.
fn wounded(state: &State, id: aftermine_sim::BuildingId, hp: u32) -> State {
    let mut value = serde_json::to_value(state).unwrap();
    for row in value["buildings"].as_array_mut().unwrap() {
        if row["id"] == serde_json::json!(id) {
            row["hp"] = serde_json::json!(hp);
        }
    }
    let state: State = serde_json::from_value(value).unwrap();
    state.validate_invariants().unwrap();
    state
}

fn cancel(building: aftermine_sim::BuildingId) -> PlayerCommand {
    cmd(0, Command::Cancel { building })
}

#[test]
fn a_cancelled_upgrade_stands_back_on_its_rung_for_the_full_price() {
    let mut state = arena(2_000, false, false).build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let price = BuildingKind::Turret.upgrade_from(0).unwrap().cost;
    let bank = |state: &State| state.player(PlayerId(0)).scrap;
    state.tick(&[upgrade(turret)]);
    common::run(&mut state, 40);
    assert_eq!(bank(&state), 2_000 - price);

    let report = state.tick(&[cancel(turret)]);
    assert!(report.events.iter().any(|event| matches!(
        event,
        Event::UpgradeCancelled { building, kind: BuildingKind::Turret, tier: 0, refund, .. }
            if *building == turret && *refund == price
    )));
    assert_eq!(bank(&state), 2_000, "the whole price comes back");
    let back = state.building(turret).unwrap();
    assert!(back.built() && back.tier == 0, "in service on its old rung");
    assert_eq!(
        back.hp,
        back.stats().max_hp,
        "an unhurt works returns whole"
    );
    state.validate_invariants().unwrap();

    // Nothing is left to cancel, and the rung can be bought again.
    let report = state.tick(&[cancel(turret)]);
    assert!(report.events.iter().any(|event| matches!(
        event,
        Event::CommandRejected {
            reason: RejectReason::BadSite,
            ..
        }
    )));
    state.tick(&[upgrade(turret)]);
    assert!(state.building(turret).unwrap().upgrading());
}

#[test]
fn a_cancelled_defense_waits_a_whole_reload_to_fire_again() {
    let mut scenario = arena(2_000, false, false);
    scenario
        .units
        .push(common::unit(1, UnitKind::Sentinel, 12, 3));
    let mut state = scenario.build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let reload = state.building(turret).unwrap().stats().weapons[0].cooldown_ticks;
    let fired = |report: &aftermine_sim::TickReport| {
        report
            .events
            .iter()
            .any(|event| matches!(event, Event::TurretFired { turret: id, .. } if *id == turret))
    };
    let mut first = None;
    for t in 0..200 {
        if fired(&state.tick(&[])) {
            first = Some(t);
            break;
        }
    }
    let first = first.expect("premise: the Turret opens fire");

    // Buying and calling off the upgrade in one breath hands the gun back
    // empty, never ready.
    let mut next = None;
    for t in first + 1..first + 1 + 3 * u64::from(reload) {
        let commands = if t == first + 1 {
            vec![upgrade(turret), cancel(turret)]
        } else {
            Vec::new()
        };
        if fired(&state.tick(&commands)) {
            next = Some(t);
            break;
        }
    }
    let next = next.expect("premise: the target stays in reach");
    assert!(
        next - first >= u64::from(reload),
        "fired at {first} and again at {next}, inside a {reload}-tick reload"
    );
}

#[test]
fn a_cancel_keeps_the_damage_and_never_repairs() {
    let fresh = arena(2_000, false, false).build().unwrap();
    let turret = find(&fresh, BuildingKind::Turret);
    let max_hp = fresh.building(turret).unwrap().stats().max_hp;
    let ticks = BuildingKind::Turret.upgrade_from(0).unwrap().build_ticks;
    for wait in [0, ticks / 2, ticks - 2] {
        let mut state = wounded(&fresh, turret, max_hp / 2);
        state.tick(&[upgrade(turret)]);
        common::run(&mut state, wait.into());
        let rebuilt = state.building(turret).unwrap();
        assert!(
            wait < ticks - 2 || rebuilt.hp * 2 > rebuilt.stats().max_hp,
            "premise: the ramp regrows past half"
        );
        state.tick(&[cancel(turret)]);
        assert_eq!(
            state.building(turret).unwrap().hp,
            max_hp / 2,
            "after {wait} ticks the damage carried in comes back with it"
        );
    }
}

#[test]
fn a_cancel_keeps_the_share_of_health_lost_while_upgrading() {
    let mut state = arena(2_000, false, false).build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let max_hp = state.building(turret).unwrap().stats().max_hp;
    state.tick(&[upgrade(turret)]);
    common::run(&mut state, 30);
    // Unhurt so far, the rebuild holds exactly what its ramp has regrown.
    let undamaged = state.building(turret).unwrap().hp;
    let mut state = wounded(&state, turret, undamaged / 2);

    state.tick(&[cancel(turret)]);
    assert_eq!(
        state.building(turret).unwrap().hp,
        max_hp * (undamaged / 2) / undamaged,
        "half the rebuild's health lost is half the old rung's"
    );
}

#[test]
fn an_upgrading_works_is_offline_and_mortal() {
    let mut scenario = arena(2_000, false, false);
    scenario.units.push(common::unit(1, UnitKind::Sapper, 8, 2));
    let mut state = scenario.build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let raider = state.units()[2].id;
    state.tick(&[upgrade(turret)]);

    // Offline: the site never fires while the raider grinds it down.
    let mut report = state.tick(&[cmd(
        1,
        orders::attack([raider], aftermine_sim::Target::Building(turret)),
    )]);
    let mut destroyed = report.events.iter().any(
        |event| matches!(event, Event::BuildingDestroyed { building, .. } if *building == turret),
    );
    for _ in 0..100 {
        assert!(
            !report
                .events
                .iter()
                .any(|e| matches!(e, Event::TurretFired { turret: t, .. } if *t == turret)),
            "an upgrading works must not fire"
        );
        if destroyed {
            break;
        }
        report = state.tick(&[]);
        destroyed = report
            .events
            .iter()
            .any(|event| matches!(event, Event::BuildingDestroyed { building, .. } if *building == turret));
    }
    assert!(destroyed, "the vulnerability window is real");
}

#[test]
fn lethal_fire_wins_an_upgrades_completion_tick() {
    let mut scenario = arena(2_000, false, false);
    scenario.units.extend([
        common::unit(1, UnitKind::Sapper, 8, 2),
        common::unit(1, UnitKind::Sapper, 9, 3),
    ]);
    let mut state = scenario.build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    let sappers: Vec<_> = state
        .units()
        .iter()
        .filter(|unit| unit.player == PlayerId(1) && unit.kind == UnitKind::Sapper)
        .map(|unit| unit.id)
        .collect();
    let ticks = BuildingKind::Turret.upgrade_from(0).unwrap().build_ticks;
    state.tick(&[upgrade(turret)]);
    for _ in 0..ticks - 2 {
        state.tick(&[]);
    }
    assert_eq!(
        state
            .building(turret)
            .unwrap()
            .construction_progress()
            .unwrap_or(0),
        ticks - 1
    );

    for &attacker in &sappers {
        common::face_target(
            &mut state,
            attacker,
            aftermine_sim::Target::Building(turret),
        );
    }
    let report = state.tick(&[cmd(
        1,
        orders::attack(sappers, aftermine_sim::Target::Building(turret)),
    )]);

    assert!(report.events.iter().any(
        |event| matches!(event, Event::BuildingDestroyed { building, .. } if *building == turret)
    ));
    assert!(report.events.iter().all(
        |event| !matches!(event, Event::BuildingCompleted { building, .. } if *building == turret)
    ));
    assert!(state.building(turret).is_none());
}

#[test]
fn a_self_upgrading_building_does_not_decay_without_workers() {
    let mut scenario = arena(2_000, false, false);
    scenario.units.clear();
    let mut state = scenario.build().unwrap();
    let turret = find(&state, BuildingKind::Turret);
    assert!(state.units().is_empty(), "premise: there are no workers");
    state.tick(&[upgrade(turret)]);

    let mut previous_hp = state.building(turret).unwrap().hp;
    for _ in 0..SITE_DECAY_PERIOD * 20 {
        state.tick(&[]);
        let building = state.building(turret).expect("the upgrade survives");
        assert!(
            building.hp >= previous_hp,
            "active self-upgrade hp must never fall ({previous_hp} -> {})",
            building.hp
        );
        previous_hp = building.hp;
    }
}

#[test]
fn a_refinery_grinds_faster_than_its_reclaimer() {
    let mut state = arena(2_000, false, true).build().unwrap();
    let reclaimer = find(&state, BuildingKind::Reclaimer);
    state.tick(&[upgrade(reclaimer)]);
    run_until_built(&mut state, reclaimer, 2_000);
    assert_eq!(state.building(reclaimer).unwrap().tier, 1);

    // The refinery credits on the shared Reclaimer clock but at its own
    // richer rate — measure one long window against the base rate.
    let bank = state.player(PlayerId(0)).scrap;
    let window = 240u64;
    for _ in 0..window {
        state.tick(&[]);
    }
    let earned = state.player(PlayerId(0)).scrap - bank;
    let base_rate = u32::try_from(window / RECLAIMER_PERIOD).unwrap();
    assert!(
        earned > base_rate,
        "a refinery out-earns the reclaimer clock ({earned} vs base {base_rate})"
    );
}

#[test]
fn the_deep_array_waits_for_the_crucible_too() {
    // Both deepest rungs sit behind the forge gate: the Array's wide
    // detection ring joins the Bulwark there.
    let mut scenario = arena(2_000, false, false);
    scenario
        .buildings
        .push(common::building(0, BuildingKind::Array, 14, 3));
    let mut state = scenario.build().unwrap();
    let array = find(&state, BuildingKind::Array);

    let report = state.tick(&[upgrade(array)]);
    assert!(
        report.events.iter().any(|e| matches!(
            e,
            Event::CommandRejected {
                reason: RejectReason::MissingPrerequisite,
                ..
            }
        )),
        "the Deep Array waits for the Crucible"
    );
    assert_eq!(state.building(array).unwrap().tier, 0, "nothing moved");

    let mut scenario = arena(2_000, true, false);
    scenario
        .buildings
        .push(common::building(0, BuildingKind::Array, 14, 3));
    let mut state = scenario.build().unwrap();
    let array = find(&state, BuildingKind::Array);
    state.tick(&[upgrade(array)]);
    run_until_built(&mut state, array, 2_000);
    let b = state.building(array).unwrap();
    assert_eq!(b.tier, 1);
    assert_eq!(b.kind.tier_name(b.tier), "deep array");
}

#[test]
fn a_reclaimer_earns_its_stated_minute() {
    let mut state = arena(2_000, false, true).build().unwrap();
    let bank = state.player(PlayerId(0)).scrap;
    for _ in 0..60 * u64::from(aftermine_sim::TICKS_PER_SECOND) {
        state.tick(&[]);
    }
    assert_eq!(
        state.player(PlayerId(0)).scrap - bank,
        aftermine_sim::stats::passive_scrap_per_minute(0)
    );
}
