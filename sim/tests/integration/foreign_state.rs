//! Worlds saved under another sim's rules. A value a check bounds by a stat
//! is pushed past today's limit, as a save from before that stat was
//! lowered would hold it: `State` refuses the world, and `ForeignState`
//! brings the value within the limit and loads it.

use crate::state_integrity::{cradle, kind_index, pending_crash, snapshot, strike};
use aftermine_sim::stats::{
    AIRCRAFT_CRASH_TICKS, BuildingKind, ORDER_QUEUE_CAP, QUEUE_CAP, SALVAGE_REFUND_PERMILLE,
};
use aftermine_sim::{ForeignState, State, UnitKind};
use chassis::fx::{Fx, Vec2Fx};
use serde_json::{Value, json};

/// Where the first unit of `kind` sits in a snapshot's list.
fn unit_index(d: &Value, kind: &str) -> usize {
    d["units"]
        .as_array()
        .unwrap()
        .iter()
        .position(|u| u["kind"] == json!(kind))
        .unwrap()
}

/// `d` as a world from another sim, which must be one today's checks
/// refuse as it stands.
fn conformed(d: Value) -> State {
    assert!(
        serde_json::from_value::<State>(d.clone()).is_err(),
        "the edit must break a check against today's stats"
    );
    serde_json::from_value::<ForeignState>(d)
        .unwrap()
        .conform()
        .unwrap()
}

#[test]
fn a_world_within_todays_stats_conforms_unchanged() {
    for d in [snapshot(), strike(), cradle()] {
        let checked: State = serde_json::from_value(d.clone()).unwrap();
        let conformed = serde_json::from_value::<ForeignState>(d)
            .unwrap()
            .conform()
            .unwrap();
        assert_eq!(conformed.hash(), checked.hash());
    }
}

#[test]
fn unit_values_over_a_lowered_limit_come_down_to_it() {
    let d = snapshot();
    let bombard = unit_index(&d, "bombard");
    let harvester = unit_index(&d, "harvester");
    let stats = UnitKind::Bombard.stats();
    let reload = stats.weapons[0].cooldown_ticks;
    let capacity = UnitKind::Harvester.stats().harvest.unwrap().capacity;

    let mut over = d.clone();
    over["units"][bombard]["hp"] = json!(stats.max_hp + 7);
    assert_eq!(conformed(over).units()[bombard].hp, stats.max_hp);

    let mut over = d.clone();
    over["units"][bombard]["cooldowns"][0] = json!(reload + 5);
    assert_eq!(conformed(over).units()[bombard].cooldowns[0], reload);

    let mut over = d.clone();
    over["units"][harvester]["worker"]["carrying"] = json!(capacity + 3);
    let carried = conformed(over).units()[harvester].worker.unwrap().carrying;
    assert_eq!(carried, capacity);

    let mut over = d;
    let order = over["units"][bombard]["order"].clone();
    over["units"][bombard]["queue"] = json!(vec![order; ORDER_QUEUE_CAP + 3]);
    assert_eq!(
        conformed(over).units()[bombard].queue.len(),
        ORDER_QUEUE_CAP
    );
}

#[test]
fn building_values_over_a_lowered_limit_come_down_to_it() {
    let d = snapshot();
    let turret = kind_index(&d, "turret");
    let stats = BuildingKind::Turret.base_stats();
    let reload = stats.weapons[0].cooldown_ticks;

    let mut over = d.clone();
    over["buildings"][turret]["hp"] = json!(stats.max_hp + 9);
    assert_eq!(conformed(over).buildings()[turret].hp, stats.max_hp);

    let mut over = d.clone();
    over["buildings"][turret]["cooldown"] = json!(reload + 4);
    assert_eq!(conformed(over).buildings()[turret].cooldown, reload);

    // A cost or hp change moves the scrap a past drain credits.
    let mut over = d;
    over["buildings"][turret]["salvage_drained"] = json!(50);
    over["buildings"][turret]["salvage_credited"] = json!(0);
    let credited = 50 * u64::from(stats.construction.cost) * SALVAGE_REFUND_PERMILLE
        / (1000 * u64::from(stats.max_hp));
    assert_eq!(
        u64::from(conformed(over).buildings()[turret].salvage_credited),
        credited
    );
}

#[test]
fn queued_units_past_a_lowered_cap_are_cancelled_and_refunded() {
    let mut over = snapshot();
    let foundry = kind_index(&over, "foundry");
    let owner = usize::try_from(over["buildings"][foundry]["player"].as_u64().unwrap()).unwrap();
    let bank = over["players"][owner]["scrap"].as_u64().unwrap();
    over["buildings"][foundry]["queue"] = json!(vec!["harvester"; QUEUE_CAP + 2]);
    let state = conformed(over);
    assert_eq!(state.buildings()[foundry].queue.len(), QUEUE_CAP);
    assert_eq!(
        u64::from(state.players()[owner].scrap),
        bank + 2 * u64::from(UnitKind::Harvester.stats().cost)
    );
}

#[test]
fn magazine_rounds_over_a_smaller_magazine_come_down_to_it() {
    let mut over = strike();
    let spire = kind_index(&over, "spire");
    let capacity = BuildingKind::Spire.magazine().unwrap().capacity;
    over["buildings"][spire]["magazine"]["loaded"] = json!(capacity + 2);
    let magazine = conformed(over).buildings()[spire].magazine.unwrap();
    assert_eq!(magazine.loaded, capacity);
    assert_eq!(magazine.ordered, 0);
}

#[test]
fn a_falling_wreck_past_a_slower_aircrafts_reach_lands_within_it() {
    let mut d = snapshot();
    let mut crash = pending_crash(&d);
    let launch: Vec2Fx = serde_json::from_value(crash["launch"].clone()).unwrap();
    let reach = UnitKind::Condor.stats().speed * Fx::from_num(AIRCRAFT_CRASH_TICKS);
    crash["impact"] = json!(launch + Vec2Fx::new(reach * Fx::from_num(2), Fx::ZERO));
    d["aircraft_crashes"] = json!([crash]);
    d["units"].as_array_mut().unwrap().remove(0);
    let state = conformed(d);
    let crash = state.aircraft_crashes()[0];
    assert!(crash.launch.dist_sq(crash.impact) <= reach * reach);
    assert!(
        crash.impact.x > launch.x,
        "the wreck keeps falling the same way"
    );
}

#[test]
fn a_world_no_adjustment_fits_is_still_refused() {
    // A producer that no longer makes a queued unit is a change of ability,
    // not of a number.
    let mut d = snapshot();
    let turret = kind_index(&d, "turret");
    d["buildings"][turret]["queue"] = json!(["sentinel"]);
    assert!(serde_json::from_value::<State>(d.clone()).is_err());
    assert!(
        serde_json::from_value::<ForeignState>(d)
            .unwrap()
            .conform()
            .is_err()
    );
}
