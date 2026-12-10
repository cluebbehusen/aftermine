//! The deserialization trust boundary, from both sides.
//!
//! One half is adversarial: a live state is serialized, one JSON pointer
//! is poked, and the forgery must be refused by name. Every row of
//! `State::validate_invariants` owes a fixture here, so a checklist row
//! that stops firing is a red test rather than a silent gap.
//!
//! The other half exercises states reached through real commands. A
//! validator row tighter than reality would refuse a state the sim
//! produces, turning hardening into data loss. A scripted run therefore
//! exercises uncommon verbs and checks every tick, while the driver's
//! shipped-map integrity sweep samples this validator and the JSON trust
//! boundary across the full authored roster.

use crate::common;
use common::{cmd, orders};

use aftermine_sim::scenario::{BuildingSpec, PlayerSpec, ScenarioMode, UnitSpec};
use aftermine_sim::stats::{BuildingKind, RULES};
use aftermine_sim::{
    BuildingId, Command, PlayerCommand, PlayerId, Scenario, State, StateIntegrityError, UnitId,
    UnitKind,
};
use serde_json::{Value, json};

#[test]
fn sandbox_cannot_restore_a_match_result_or_elimination_stamp() {
    let mut scenario = Scenario::skirmish();
    scenario.mode = aftermine_sim::scenario::ScenarioMode::Sandbox;
    let original = serde_json::to_value(scenario.build().unwrap()).unwrap();
    for (pointer, value) in [
        ("/result", json!({"outcome": "draw"})),
        ("/players/0/eliminated_at", json!(0)),
    ] {
        let mut forged = original.clone();
        *forged.pointer_mut(pointer).unwrap() = value;
        let error = serde_json::from_value::<State>(forged).unwrap_err();
        assert!(error.to_string().contains("sandbox contains"), "{error}");
    }
}

/// A two-seat arena with a standing Fabricator and enough open ground for
/// siege.
fn arena() -> Scenario {
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "integrity-arena".into(),
        map: vec![
            "####################".into(),
            "#1.................#".into(),
            "#..................#".into(),
            "#....s.............#".into(),
            "#..................#".into(),
            "#.........E........#".into(),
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
                scrap: 900,
                bot: false,
                bot_config: None,
            },
            PlayerSpec {
                name: "East".into(),
                team: None,
                scrap: 900,
                bot: false,
                bot_config: None,
            },
        ],
        units: vec![
            UnitSpec {
                player: 0,
                kind: UnitKind::Harvester,
                x: 4,
                y: 4,
            },
            UnitSpec {
                player: 0,
                kind: UnitKind::Bombard,
                x: 12,
                y: 6,
            },
            UnitSpec {
                player: 1,
                kind: UnitKind::Sentinel,
                x: 15,
                y: 6,
            },
            UnitSpec {
                player: 1,
                kind: UnitKind::Harvester,
                x: 16,
                y: 4,
            },
        ],
        buildings: vec![
            BuildingSpec {
                player: 0,
                kind: BuildingKind::Fabricator,
                x: 4,
                y: 7,
            },
            BuildingSpec {
                player: 0,
                kind: BuildingKind::Turret,
                x: 8,
                y: 7,
            },
        ],
        meta: None,
    }
}

fn run(state: &mut State, ticks: u32) {
    for _ in 0..ticks {
        state.tick(&[]);
    }
}

/// The base snapshot the forgeries are cut from: a few ticks in, so
/// orders, walks, and memories are real rather than freshly assembled.
/// The id of the Foundry `player` owns in the document `d`.
fn foundry_of(d: &Value, player: &Value) -> Value {
    d["buildings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| &b["player"] == player && b["kind"] == "foundry")
        .unwrap()["id"]
        .clone()
}

pub(crate) fn snapshot() -> Value {
    let mut state = arena().build().unwrap();
    let (harvester, bombard) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[
        cmd(
            0,
            orders::harvest([harvester], chassis::grid::TilePos::new(5, 3)),
        ),
        cmd(
            0,
            orders::hunt([bombard], chassis::grid::TilePos::new(12, 6)),
        ),
    ]);
    run(&mut state, 20);
    doc(&state)
}

/// West's Spire, loaded by surgery, launches at East's Foundry; the
/// warhead flies until East has tracked it, while East's Lattice assembles
/// its first interceptor. Every piece of magazine, launch-deck, warhead and
/// tracking state is live in the result.
pub(crate) fn strike() -> Value {
    let mut scenario = arena();
    scenario.buildings.extend([
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Spire,
            x: 7,
            y: 1,
        },
        BuildingSpec {
            player: 1,
            kind: BuildingKind::Lattice,
            x: 14,
            y: 1,
        },
    ]);
    let mut d = doc(&scenario.build().unwrap());
    let spire = kind_index(&d, "spire");
    d["buildings"][spire]["magazine"]["loaded"] = json!(1);
    let silo = BuildingId(u32::try_from(d["buildings"][spire]["id"].as_u64().unwrap()).unwrap());
    let mut state: State = serde_json::from_value(d).unwrap();
    state.tick(&[cmd(
        0,
        Command::Launch {
            building: silo,
            target: chassis::grid::TilePos::new(17, 8),
        },
    )]);
    for _ in 0..200 {
        if state
            .vision(PlayerId(1))
            .warheads()
            .first()
            .is_some_and(aftermine_sim::vision::WarheadTrack::tracked)
        {
            return doc(&state);
        }
        state.tick(&[]);
    }
    panic!("East never tracked the warhead");
}

/// West raises a Maw cradle with four Excavators and a fifth standing by,
/// a few ticks after the first work landed, so the cradle is public and
/// its crew are live holders.
pub(crate) fn cradle() -> Value {
    let mut scenario = arena();
    scenario.players[0].scrap = aftermine_sim::stats::UnitKind::Maw.stats().cost;
    scenario.buildings.extend([
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Crucible,
            x: 13,
            y: 1,
        },
        BuildingSpec {
            player: 0,
            kind: BuildingKind::Extractor,
            x: 10,
            y: 5,
        },
    ]);
    scenario.units.extend((2..7).map(|x| UnitSpec {
        player: 0,
        kind: UnitKind::Excavator,
        x,
        y: 9,
    }));
    let mut d = doc(&scenario.build().unwrap());
    let extractor = kind_index(&d, "extractor");
    d["buildings"][extractor]["tier"] = json!(1);
    let mut state: State = serde_json::from_value(d).unwrap();
    let crew: Vec<UnitId> = state
        .units()
        .iter()
        .filter(|u| u.kind == UnitKind::Excavator)
        .map(|u| u.id)
        .take(4)
        .collect();
    let report = state.tick(&[cmd(
        0,
        orders::build(
            crew,
            BuildingKind::MawCradle,
            chassis::grid::TilePos::new(7, 1),
        ),
    )]);
    assert!(
        !report
            .events
            .iter()
            .any(|e| matches!(e, aftermine_sim::Event::CommandRejected { .. })),
        "{:?}",
        report.events
    );
    for _ in 0..400 {
        state.tick(&[]);
        if state
            .buildings()
            .iter()
            .any(|b| b.kind == BuildingKind::MawCradle && b.is_public())
        {
            return doc(&state);
        }
    }
    panic!("West's crew never started the cradle");
}

/// Where the first building of `kind` sits in a snapshot's list.
pub(crate) fn kind_index(d: &Value, kind: &str) -> usize {
    d["buildings"]
        .as_array()
        .unwrap()
        .iter()
        .position(|b| b["kind"] == json!(kind))
        .unwrap()
}

fn doc(state: &State) -> Value {
    serde_json::from_str(&serde_json::to_string(state).unwrap()).unwrap()
}

/// The refusal a forged snapshot earns. Deserialization is the only path
/// into a `State`, so the validator speaks through serde's error.
fn refusal(doc: Value) -> String {
    serde_json::from_value::<State>(doc)
        .expect_err("a forged snapshot must never become a state")
        .to_string()
}

#[test]
fn ground_motor_speed_is_validated_and_survives_continuation() {
    use chassis::fx::Fx;
    use chassis::grid::TilePos;
    let mut state = arena().build().unwrap();
    let id = state.units()[0].id;
    state.tick(&[cmd(0, orders::run([id], TilePos::new(8, 5)))]);
    for _ in 0..20 {
        state.tick(&[]);
    }
    let mut restored: State = serde_json::from_value(doc(&state)).unwrap();
    for _ in 0..100 {
        assert_eq!(state.tick(&[]), restored.tick(&[]));
        assert_eq!(state.hash(), restored.hash());
    }
    for speed in [
        -Fx::ONE,
        UnitKind::Harvester.stats().speed + Fx::from_bits(1),
    ] {
        let mut forged = doc(&state);
        forged["units"][0]["motor"]["speed"] = serde_json::to_value(speed).unwrap();
        assert!(refusal(forged).contains("invalid ground motor speed"));
    }
}

/// A well-formed shell, for fixtures that need one in the sky.
fn shell(shooter: &Value, player: u32, impact_bits: i64) -> Value {
    json!({
        "shooter": shooter,
        "kind": "shell",
        "player": player,
        "launch": {"x": {"bits": 0}, "y": {"bits": 0}},
        "impact": {"x": {"bits": impact_bits}, "y": {"bits": 0}},
        "launched_at": 0,
        "arrival": 40,
        "damage": 40,
        "targets": {"ground": true, "air": false},
        "splash": {"bits": 4_294_967_296_i64},
    })
}

/// A well-formed memory of an enemy building.
fn ghost(owner: u32, x: i32, y: i32) -> Value {
    json!({"kind": "turret", "owner": owner, "anchor": {"x": x, "y": y}, "hp": 350})
}

/// A well-formed recent allied impact record, its fire from the east.
fn incident(x: i32, y: i32, expires_at: u64) -> Value {
    incident_from(x, y, 0, expires_at)
}

/// A well-formed round out of the fog landing on (`x`, `y`) from a Lancer,
/// entering sight on the tile east of it.
fn fog_shot(x: i32, y: i32, expires_at: u64) -> Value {
    json!({
        "entry": {"x": x.saturating_add(1), "y": y},
        "impact": {"x": x, "y": y},
        "from": 0,
        "shooter": {"unit": "lancer"},
        "expires_at": expires_at,
    })
}

/// A well-formed recent allied impact record, its fire from compass point
/// `from`.
fn incident_from(x: i32, y: i32, from: u8, expires_at: u64) -> Value {
    json!({"tile": {"x": x, "y": y}, "from": from, "expires_at": expires_at})
}

#[test]
fn the_base_snapshot_is_accepted() {
    // Every forgery below is a single poke on this document; if the
    // document itself were refused, the fixtures would prove nothing.
    let base = snapshot();
    let restored: State = serde_json::from_value(base.clone()).expect("a real state round-trips");
    assert_eq!(doc(&restored), base, "the round trip is lossless");
}

#[test]
fn a_carried_shooters_shell_stays_valid_and_must_launch_before_it_lands() {
    let mut scenario = arena();
    scenario.units = vec![
        UnitSpec {
            player: 0,
            kind: UnitKind::Bombard,
            x: 8,
            y: 4,
        },
        UnitSpec {
            player: 0,
            kind: UnitKind::Skyhook,
            x: 9,
            y: 4,
        },
    ];
    let mut base = doc(&scenario.build().unwrap());
    base["shells"] = json!([shell(&json!({"kind": "unit", "id": 0}), 0, 4_294_967_296)]);
    let walker = base["units"].as_array_mut().unwrap().remove(0);
    base["units"][0]["cargo"] = json!([as_rider(&walker)]);
    let restored: State =
        serde_json::from_value(base.clone()).expect("a carried shooter's shell remains valid");
    assert_eq!(doc(&restored), base);
    let mut forged = base.clone();
    forged["shells"][0]["launched_at"] = json!(41);
    assert!(refusal(forged).contains("lands before it launched"));
    base["units"][0]["cargo"] = json!([]);
    serde_json::from_value::<State>(base).expect("a shell outlives its destroyed shooter");
}

#[test]
fn well_formed_additions_are_accepted() {
    // The hand-written shell, ghost, and contact shapes the forgeries
    // mutate must themselves be legal — otherwise a fixture could be
    // passing for the wrong reason.
    let mut base = snapshot();
    let shift = 100 - base["tick"].as_u64().unwrap();
    base["tick"] = json!(100);
    base["shells"].as_array_mut().unwrap().push(shell(
        &json!({"kind": "unit", "id": 1}),
        0,
        4_294_967_296,
    ));
    // A remembered Bulwark holds more than a Turret's base hit points.
    let mut bulwark = ghost(1, 14, 5);
    bulwark["tier"] = json!(2);
    bulwark["hp"] = json!(900);
    base["vision"][0]["ghosts"]
        .as_array_mut()
        .unwrap()
        .extend([ghost(1, 12, 5), bulwark]);
    for view in base["vision"].as_array_mut().unwrap() {
        for track in view["tracking"]["tracks"].as_array_mut().unwrap() {
            for sample in track["history"].as_array_mut().unwrap() {
                sample["tick"] = json!(sample["tick"].as_u64().unwrap() + shift);
            }
        }
    }
    base["vision"][0]["salvage_incidents"] = json!([
        incident(4, 3, 100),
        incident_from(4, 3, 9, 100),
        incident(2, 4, 100)
    ]);
    base["vision"][0]["shell_impacts"] = json!([
        incident(4, 3, 100),
        incident(
            2,
            4,
            100 + aftermine_sim::stats::RULES.shell_impact_memory_ticks
        ),
    ]);
    base["vision"][0]["downed_shells"] = json!([incident_from(4, 3, 12, 100)]);
    base["vision"][0]["fog_shots"] = json!([
        fog_shot(4, 3, 100),
        fog_shot(
            2,
            4,
            100 + aftermine_sim::stats::RULES.fog_shot_memory_ticks
        ),
    ]);
    let bombard = base["units"][1]["id"].clone();
    base["units"][0]["order"] = json!({"order": "accompany", "unit": bombard, "weld": bombard});
    let owner = base["buildings"][0]["player"].clone();
    let own = base["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["player"] == owner)
        .unwrap()["id"]
        .clone();
    base["buildings"][0]["rally"] = json!({"unit": own});
    base["next_march_id"] = json!(2);
    base["units"][1]["queue"] = json!([
        {"order": "run", "goal": {"x": 6, "y": 2, "march": 0}},
        {"order": "advance", "goal": {"x": 7, "y": 2, "march": 1}},
    ]);
    serde_json::from_value::<State>(base).expect("legal additions stay legal");
}

#[test]
fn tending_walks_and_switched_off_workers_are_legal() {
    let bombard = snapshot()["units"][1]["id"].clone();
    // A trip from an idle post welding the Bombard, alone in its program.
    let mut trip = snapshot();
    trip["units"][0]["order"] =
        json!({"order": "tend", "goal": {"x": 6, "y": 2}, "weld": {"kind": "unit", "id": bombard}});
    trip["units"][0].as_object_mut().unwrap().remove("queue");
    trip["units"][0]["worker"]["idle_weld_off"] = json!(true);
    let state: State = serde_json::from_value(trip).expect("a trip is legal");
    let worker = state.units()[0].id;
    assert!(!state.unit(worker).unwrap().idle_weld());
    assert!(state.unit(worker).unwrap().on_idle_trip());
    // A patrol of tending legs, the active one welding.
    let mut patrol = snapshot();
    patrol["units"][0]["looping"] = json!(true);
    patrol["units"][0]["order"] =
        json!({"order": "tend", "goal": {"x": 6, "y": 2}, "weld": {"kind": "unit", "id": bombard}});
    patrol["units"][0]["queue"] = json!([{"order": "tend", "goal": {"x": 3, "y": 3}}]);
    let state: State = serde_json::from_value(patrol).expect("a tending patrol is legal");
    assert!(!state.units()[0].on_idle_trip());
    // A trip welding the worker's own Foundry.
    let mut repair = snapshot();
    let foundry = foundry_of(&repair, &repair["units"][0]["player"]);
    repair["units"][0]["order"] = json!({
        "order": "tend",
        "goal": {"x": 6, "y": 2},
        "weld": {"kind": "building", "id": foundry},
    });
    repair["units"][0].as_object_mut().unwrap().remove("queue");
    serde_json::from_value::<State>(repair).expect("tending an own building is legal");
    // A switched-off worker riding a transport, reached by play.
    let mut scenario = arena();
    scenario.buildings.clear();
    scenario.units = vec![
        UnitSpec {
            player: 0,
            kind: UnitKind::Harvester,
            x: 4,
            y: 4,
        },
        UnitSpec {
            player: 0,
            kind: UnitKind::Skyhook,
            x: 4,
            y: 5,
        },
    ];
    let mut state = scenario.build().unwrap();
    let (rider, transport) = (state.units()[0].id, state.units()[1].id);
    state.tick(&[cmd(
        0,
        Command::SetIdleWeld {
            units: vec![rider],
            enabled: false,
        },
    )]);
    state.tick(&[cmd(0, orders::load([rider], transport))]);
    run(&mut state, 100);
    let ride = doc(&state);
    assert_eq!(ride["units"][0]["cargo"][0]["idle_weld_off"], json!(true));
    let restored: State = serde_json::from_value(ride).expect("a switched-off rider is legal");
    assert_eq!(restored.hash(), state.hash());
}

#[test]
fn a_decided_state_may_age_past_remembered_expiries() {
    let mut base = snapshot();
    base["tick"] = json!(100);
    base["result"] = json!({"outcome": "victory", "team": 0});
    base["vision"][0]["salvage_incidents"] = json!([incident(3, 3, 99)]);
    base["vision"][0]["shell_impacts"] = json!([incident(3, 3, 99)]);
    base["vision"][0]["downed_shells"] = json!([incident(3, 3, 99)]);
    base["vision"][0]["fog_shots"] = json!([fog_shot(3, 3, 99)]);
    serde_json::from_value::<State>(base)
        .expect("decided worlds stop refreshing vision while their clock may still advance");
}

/// Every `StateIntegrityError` variant with one rendered example, each
/// aimed at seat p0 and entity 0. The table expands to an exhaustive match,
/// so a new variant does not compile until it has a row, and to the
/// examples that the forgeries' fragments are matched against.
macro_rules! checklist {
    ($($variant:ident $(($($arg:expr),+))? $({ $($field:ident: $value:expr),+ })?,)+) => {
        fn checklist() -> Vec<StateIntegrityError> {
            use StateIntegrityError as E;
            let _every_variant_has_a_row = |e: E| match e {
                $(E::$variant { .. } => {})+
            };
            vec![$(E::$variant $(($($arg),+))? $({ $($field: $value),+ })?),+]
        }
    };
}

checklist! {
    NoPlayers,
    TooManyPlayers,
    ForeignTeam(PlayerId(0)),
    InvalidRecoveryLedger(PlayerId(0)),
    UnknownVictoryTeam(0),
    MalformedMapGrid,
    MapTooLarge { width: 300, height: 1 },
    VisionTableMismatch,
    MalformedVisionGrid,
    UnsortedUnits,
    UnsortedBuildings,
    StaleUnitCounter,
    StaleBuildingCounter,
    TickBeyondEnvelope,
    EliminationBeyondEnvelope(PlayerId(0)),
    IdCounterBeyondEnvelope,
    ForeignUnitOwner(UnitId(0)),
    UnitHpOutOfRange(UnitId(0)),
    UnitProgressOutOfRange(UnitId(0)),
    UnitCooldownOutOfRange(UnitId(0)),
    OverlongUnitQueue(UnitId(0)),
    UnitOutsideEnvelope(UnitId(0)),
    HarvestSourceOutsideZone(UnitId(0)),
    UnmintedOrderTarget(UnitId(0)),
    ForeignBuildingOwner(BuildingId(0)),
    BuildingHpOutOfRange(BuildingId(0)),
    BuildingProgressOutOfRange(BuildingId(0)),
    InvalidBuildingPhase(BuildingId(0)),
    BuildingCooldownOutOfRange(BuildingId(0)),
    UnmintedBuildingFocus(BuildingId(0)),
    InvalidBuildingFocus(BuildingId(0)),
    OverlongBuildingQueue(BuildingId(0)),
    UnproducibleQueueEntry(BuildingId(0)),
    BuildingOutsideEnvelope(BuildingId(0)),
    IncoherentSalvageLedger(BuildingId(0)),
    TierBeyondLadder(BuildingId(0)),
    OverlappingBuildings(BuildingId(0), BuildingId(1)),
    ForeignShellOwner(0),
    ShellOutsideEnvelope(0),
    UnmintedShellShooter(0),
    ForeignGhostOwner(PlayerId(0)),
    FriendlyGhost(PlayerId(0)),
    GhostOutsideEnvelope(PlayerId(0)),
    UnsortedGhosts(PlayerId(0)),
    ContactOutsideEnvelope(PlayerId(0)),
    UnsortedContacts(PlayerId(0)),
    OverlongSalvageIncidentMemory(PlayerId(0)),
    SalvageIncidentOutsideEnvelope(PlayerId(0)),
    ExpiredSalvageIncident(PlayerId(0)),
    SalvageIncidentExpiryBeyondHorizon(PlayerId(0)),
    UnsortedSalvageIncidents(PlayerId(0)),
    OverlongShellImpactMemory(PlayerId(0)),
    ShellImpactOutsideEnvelope(PlayerId(0)),
    ExpiredShellImpact(PlayerId(0)),
    ShellImpactExpiryBeyondHorizon(PlayerId(0)),
    UnsortedShellImpacts(PlayerId(0)),
    OverlongDownedShellMemory(PlayerId(0)),
    DownedShellOutsideEnvelope(PlayerId(0)),
    ExpiredDownedShell(PlayerId(0)),
    DownedShellExpiryBeyondHorizon(PlayerId(0)),
    UnsortedDownedShells(PlayerId(0)),
    OverlongFogShotMemory(PlayerId(0)),
    FogShotOutsideEnvelope(PlayerId(0)),
    ExpiredFogShot(PlayerId(0)),
    FogShotExpiryBeyondHorizon(PlayerId(0)),
    UnsortedFogShots(PlayerId(0)),
    UnitPartMismatch(UnitId(0)),
    CargoBeyondCapacity(UnitId(0)),
    UncarriableCargo(UnitId(0)),
    CargoHpOutOfRange(UnitId(0)),
    InvalidDangerRetry(UnitId(0)),
    InvalidWorkEndpoint(UnitId(0)),
    AliasedCargoId,
    EliminationInTheFuture(PlayerId(0)),
    InvalidUnloading(UnitId(0)),
    CargoCooldownOutOfRange(UnitId(0)),
    NonCanonicalGoal(UnitId(0)),
    LandedOffCenter(UnitId(0)),
    LandedWithPath(UnitId(0)),
    LandedUnescapable(UnitId(0)),
    LandedOnUnstandableGround(UnitId(0)),
    LandedOverlap(UnitId(0), UnitId(1)),
    ShellLaunchedAfterArrival(0),
    InvalidUnitBraces(UnitId(0)),
    SandboxElimination,
    InvalidGroundSpeed(UnitId(0)),
    InvalidAirMotion(UnitId(0)),
    InvalidAircraftCrash(0),
    InvalidContactTracking(PlayerId(0)),
    InvalidProvisionalSite(BuildingId(0)),
    InvalidReturnCargo(UnitId(0)),
    ScrapBeyondCapacity(UnitId(0)),
    InvalidStallTicks(UnitId(0)),
    InvalidLeashClock(UnitId(0)),
    GhostTierBeyondLadder(PlayerId(0)),
    GhostHpOutOfRange(PlayerId(0)),
    DamageStampInTheFuture(UnitId(0)),
    PointDefenseOutOfRange(UnitId(0)),
    InvalidEscort(UnitId(0)),
    InvalidRally(BuildingId(0)),
    InvalidRetirement(UnitId(0)),
    InvalidScoutOrder(UnitId(0)),
    InvalidRadarDeploy(UnitId(0)),
    InvalidMagazine(BuildingId(0)),
    InvalidLauncher(BuildingId(0)),
    UnsortedWarheads,
    StaleWarheadCounter,
    ForeignWarheadOwner(0),
    InvalidWarheadFlight(0),
    InvalidWarheadTracking(PlayerId(0)),
    CrewBeyondCap(BuildingId(0)),
    MountsOutOfRange(UnitId(0)),
    InvalidDroneBay(UnitId(0)),
    StrayDrone(UnitId(0)),
    InvalidTend(UnitId(0)),
    GunMismatch(BuildingId(0)),
    InvalidClearingRoute(UnitId(0)),
    InvalidMarch(UnitId(0)),
}

/// One forgery: what it is called, the single poke that makes it, and
/// the fragment of the refusal it must earn.
type Forgery = (&'static str, fn(&mut Value), &'static str);

/// A dormant, well-formed Sentinel rider cut from the enemy Sentinel's
/// serialized shape: fresh id below the counter, idle, owner seat 0.
fn well_formed_rider(d: &Value) -> Value {
    let next = d["next_unit_id"].as_u64().expect("counter serialized");
    let mut rider = as_rider(&d["units"][2]);
    rider["id"] = json!(next - 1);
    rider["hp"] = json!(10);
    rider
}

/// What a walking unit keeps once it boards.
fn as_rider(unit: &Value) -> Value {
    let mut rider = json!({
        "id": unit["id"],
        "kind": unit["kind"],
        "hp": unit["hp"],
        "cooldowns": unit["cooldowns"],
    });
    // Zero scrap and a zero heading are left out, as a rider serializes them.
    for key in ["carrying", "heading", "turret_heading", "point_defense"] {
        if let Some(value) = unit.get(key).filter(|value| **value != json!(0)) {
            rider[key] = value.clone();
        }
    }
    rider
}

/// Rewrites units[0] (the working Harvester) into a plausible Skyhook
/// so cargo clauses past the transport gate can be probed one at a time.
fn make_transport(d: &mut Value) {
    d["units"][0]["kind"] = json!("skyhook");
    d["units"][0]["hp"] = json!(150);
    d["units"][0]["order"] = json!({"order": "idle"});
    let unit = d["units"][0].as_object_mut().expect("unit is a map");
    unit.remove("worker");
    unit.insert("motor".into(), json!({"motor": "airborne"}));
    unit.remove("path");
    unit.remove("leash");
    unit.remove("queue");
}

#[test]
fn scrap_load_is_bounded_for_walking_and_carried_units() {
    for carried in [false, true] {
        for kind in [UnitKind::Harvester, UnitKind::Excavator, UnitKind::Sentinel] {
            let mut scenario = arena();
            scenario.buildings.clear();
            scenario.units = vec![
                UnitSpec {
                    player: 0,
                    kind,
                    x: 4,
                    y: 4,
                },
                UnitSpec {
                    player: 0,
                    kind: UnitKind::Skyhook,
                    x: 4,
                    y: 5,
                },
            ];
            let mut state = scenario.build().unwrap();
            if carried {
                let rider = state.units()[0].id;
                let transport = state.units()[1].id;
                state.tick(&[cmd(0, orders::load([rider], transport))]);
                for _ in 0..100 {
                    if state.unit(rider).is_none() {
                        break;
                    }
                    state.tick(&[]);
                }
                assert_eq!(state.unit(transport).unwrap().cargo.len(), 1);
            }
            let base = serde_json::to_value(&state).unwrap();
            let capacity = kind.stats().harvest.map_or(0, |harvest| harvest.capacity);
            for amount in [0, capacity, capacity + 1, 1_000_000] {
                let mut data = base.clone();
                if carried {
                    data["units"][0]["cargo"][0]["carrying"] = json!(amount);
                } else {
                    data["units"][0]["worker"]["carrying"] = json!(amount);
                }
                let restored = serde_json::from_value::<State>(data);
                if !carried && kind.stats().harvest.is_none() {
                    // A walking machine without harvest gear has nowhere to
                    // hold scrap at all.
                    assert!(
                        restored
                            .unwrap_err()
                            .to_string()
                            .contains("parts that do not match its kind")
                    );
                } else if amount <= capacity {
                    let state = restored.unwrap();
                    let round_trip: State =
                        serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
                    assert_eq!(state.hash(), round_trip.hash());
                } else {
                    assert!(
                        restored
                            .unwrap_err()
                            .to_string()
                            .contains("scrap beyond its harvest capacity")
                    );
                }
            }
        }
    }
}

/// Rewrites units[0] (the working Harvester) into an idle Mantle holding
/// the given point-defense state.
fn make_mantle(d: &mut Value, point_defense: Value) {
    d["units"][0]["kind"] = json!("mantle");
    d["units"][0]["hp"] = json!(350);
    d["units"][0]["order"] = json!({"order": "idle"});
    d["units"][0]["progress"] = json!(0);
    d["units"][0]["point_defense"] = point_defense;
    let unit = d["units"][0].as_object_mut().expect("unit is a map");
    unit.remove("worker");
    unit.remove("path");
    unit.remove("leash");
    unit.remove("queue");
}

/// Rewrites units[0] (the working Harvester) into an idle, hovering Roc
/// holding the given gun state.
fn make_roc(d: &mut Value, mounts: Value) {
    d["units"][0]["kind"] = json!("roc");
    d["units"][0]["hp"] = json!(4500);
    d["units"][0]["order"] = json!({"order": "idle"});
    d["units"][0]["progress"] = json!(0);
    d["units"][0]["motor"] = json!({"motor": "airborne"});
    d["units"][0]["mounts"] = mounts;
    d["units"][0]["bay"] = json!({"autofill": true});
    let unit = d["units"][0].as_object_mut().expect("unit is a map");
    unit.remove("worker");
    unit.remove("path");
    unit.remove("leash");
    unit.remove("queue");
}

/// Reshapes unit 0 into an airborne drone flying for `host`, if any.
fn make_drone(d: &mut Value, host: Option<u32>) {
    d["units"][0]["kind"] = json!("drone");
    d["units"][0]["hp"] = json!(40);
    d["units"][0]["order"] = json!({"order": "idle"});
    d["units"][0]["progress"] = json!(0);
    d["units"][0]["motor"] = json!({"motor": "airborne"});
    let unit = d["units"][0].as_object_mut().expect("unit is a map");
    unit.remove("worker");
    unit.remove("path");
    unit.remove("leash");
    unit.remove("queue");
    unit.remove("turret_heading");
    if let Some(host) = host {
        unit.insert("host".into(), json!(host));
    }
}

/// A carried Mantle with the given point-defense state aboard a Skyhook.
fn carry_mantle(d: &mut Value, point_defense: Option<Value>) {
    let mut rider = well_formed_rider(d);
    rider["kind"] = json!("mantle");
    // The Sentinel it is cut from turns a turret the Mantle lacks.
    rider
        .as_object_mut()
        .expect("rider is a map")
        .remove("turret_heading");
    if let Some(point_defense) = point_defense {
        rider["point_defense"] = point_defense;
    }
    make_transport(d);
    d["units"][0]["cargo"] = json!([rider]);
}

/// Reshapes unit 0 into a Condor parked on a tile center, facing east
/// with open sky ahead of it.
fn make_landed(d: &mut Value) {
    d["units"][0]["kind"] = json!("condor");
    d["units"][0]["hp"] = json!(260);
    d["units"][0]["order"] = json!({"order": "idle"});
    d["units"][0]
        .as_object_mut()
        .expect("unit is a map")
        .remove("worker");
    d["units"][0]["pos"] = json!({
        "x": {"bits": chassis::fx::Fx::lit("4.5").to_bits()},
        "y": {"bits": chassis::fx::Fx::lit("4.5").to_bits()},
    });
    d["units"][0]["heading"] = json!(0);
    d["units"][0]["motor"] = json!({"motor": "landed"});
    let unit = d["units"][0].as_object_mut().expect("unit is a map");
    unit.remove("path");
    unit.remove("leash");
    unit.remove("queue");
}

/// Every checklist row, one forgery each. The expectation is the
/// message fragment the row names its victim with, so a row that stops
/// firing (or starts blaming the wrong entity) reads as a failure here.
#[test]
fn leash_clocks_are_bounded_at_deserialization() {
    for (field, bound) in [
        ("patience", aftermine_sim::stats::RULES.leash_patience),
        (
            "cooldown",
            aftermine_sim::stats::RULES.leash_reacquire_cooldown,
        ),
    ] {
        let mut document = snapshot();
        document["units"][0]["leash"] = json!({"anchor": {"x": 4, "y": 4}});
        for value in [0, bound] {
            document["units"][0]["leash"][field] = json!(value);
            serde_json::from_value::<State>(document.clone()).expect("legal leash clock boundary");
        }
        for value in [bound + 1, u16::MAX] {
            document["units"][0]["leash"][field] = json!(value);
            assert!(
                refusal(document.clone()).contains("invalid leash clock"),
                "{field}={value}"
            );
        }
    }
}

#[test]
fn remembered_fire_from_no_compass_point_is_refused() {
    for (memory, from) in [("salvage_incidents", 16), ("shell_impacts", 255)] {
        let mut forged = snapshot();
        forged["vision"][0][memory] = json!([incident_from(4, 3, from, 100)]);
        let message = refusal(forged);
        assert!(
            message.contains(&format!("compass point {from} is not below 16")),
            "{memory}: {message}"
        );
    }
}

#[test]
#[expect(clippy::too_many_lines, reason = "one forgery per checklist row")]
fn every_checklist_row_refuses_its_forgery() {
    let fixtures: Vec<Forgery> = vec![
        (
            "release without cargo",
            |d| {
                d["units"][0]["worker"]["carrying"] = json!(0);
                d["units"][0]["worker"]["unloading"] = json!({"foundry": 0, "elapsed": 3});
            },
            "unit u0 carries invalid unloading state",
        ),
        (
            "endpoint outside its goal",
            |d| {
                d["units"][0]["path"] = json!({"goal": {"x": 4, "y": 4}, "waypoints": [{"x": 4, "y": 4}], "next": 0, "final_point": chassis::grid::TilePos::new(8, 4).center()});
            },
            "unit u0 carries an invalid work endpoint",
        ),
        (
            "an airframe on a clearing route",
            |d| {
                make_transport(d);
                d["units"][0]["path"] = json!({"goal": {"x": 4, "y": 4}, "waypoints": [{"x": 4, "y": 4}], "next": 0, "clearing": true});
            },
            "unit u0 follows a clearing route without a ground chassis",
        ),
        (
            "sandbox match result",
            |d| {
                d["mode"] = json!("sandbox");
                d["result"] = json!({"outcome": "draw"});
            },
            "sandbox contains an elimination stamp or a game result",
        ),
        (
            "an oversized chase allowance",
            |d| d["units"][0]["leash"] = json!({"anchor": {"x": 4, "y": 4}, "patience": u16::MAX}),
            "unit u0 carries an invalid leash clock",
        ),
        (
            "an oversized scrap load",
            |d| d["units"][0]["worker"]["carrying"] = json!(1_000_000),
            "unit u0 carries scrap beyond its harvest capacity",
        ),
        (
            "a ground machine flying",
            |d| d["units"][0]["motor"] = json!({"motor": "airborne"}),
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "an airframe drifting faster than it can fly",
            |d| {
                make_transport(d);
                d["units"][0]["motor"]["motion"] =
                    json!({"x": {"bits": i64::MAX}, "y": {"bits": 0}});
            },
            "unit u0 carries invalid airborne motion",
        ),
        (
            "a live aircraft also scheduled to crash",
            |d| {
                d["aircraft_crashes"] = json!([pending_crash(d)]);
            },
            "invalid pending aircraft crash 0",
        ),
        (
            "an empty player table",
            |d| d["players"] = json!([]),
            "no players",
        ),
        (
            "more seats than a player id can address",
            |d| {
                let seat = d["players"][0].clone();
                d["players"] = json!(vec![seat; 257]);
            },
            "more players than a player id can address",
        ),
        (
            "a team index no seat carries",
            |d| d["players"][0]["team"] = json!(9),
            "player p0 sits on a team outside the table",
        ),
        (
            "an emergency entitlement larger than its captured target",
            |d| {
                d["players"][0]["recovery"] =
                    json!({"recovery": "active", "target": 50, "allowance": 51});
            },
            "player p0 carries an invalid recovery ledger",
        ),
        (
            "a victory for a team no seat carries",
            |d| d["result"] = json!({"outcome": "victory", "team": 9}),
            "victory names team 9, which no player carries",
        ),
        (
            "a truncated map grid",
            |d| {
                d["map"]["grid"]["cells"].as_array_mut().unwrap().pop();
            },
            "map grid dimensions disagree with its cells",
        ),
        (
            "an extractor frame parked on a scrap node",
            |d| {
                // Parse would refuse this shape outright; the wire
                // must too, or restoration and harvesting stack on
                // one tile. Plant scrap under the first frame anchor.
                let frame = d["map"]["extractor_frames"][0].clone();
                let (x, y) = (
                    usize::try_from(frame["x"].as_i64().unwrap()).unwrap(),
                    usize::try_from(frame["y"].as_i64().unwrap()).unwrap(),
                );
                let width = usize::try_from(d["map"]["grid"]["width"].as_u64().unwrap()).unwrap();
                d["map"]["grid"]["cells"][y * width + x]["scrap"] = json!(40);
            },
            "map grid dimensions disagree with its cells",
        ),
        (
            "a cliff on a map with no levels",
            |d| {
                d["map"]["grid"]["cells"][0]["terrain"] = json!("cliff");
            },
            "map grid dimensions disagree with its cells",
        ),
        (
            "a levels layer holding a single level",
            |d| {
                let (width, height) = (
                    d["map"]["grid"]["width"].clone(),
                    d["map"]["grid"]["height"].clone(),
                );
                let cells = d["map"]["grid"]["cells"].as_array().unwrap().len();
                d["map"]["elevation"] = json!({"width": width, "height": height, "cells": vec![json!({"level": 1}); cells]});
            },
            "map grid dimensions disagree with its cells",
        ),
        (
            "a levels layer smaller than the map",
            |d| {
                d["map"]["elevation"] =
                    json!({"width": 1, "height": 2, "cells": [{"level": 1}, {"level": 2}]});
            },
            "map grid dimensions disagree with its cells",
        ),
        (
            "ground at two levels touching with no cliff between",
            |d| {
                let (width, height) = (
                    d["map"]["grid"]["width"].clone(),
                    d["map"]["grid"]["height"].clone(),
                );
                let cells = d["map"]["grid"]["cells"].as_array().unwrap().len();
                let mut levels = vec![json!({"level": 1}); cells];
                // The middle of the map is open ground on every shipped
                // arena, so one raised tile there touches lower ground.
                let w = usize::try_from(width.as_u64().unwrap()).unwrap();
                let h = usize::try_from(height.as_u64().unwrap()).unwrap();
                let middle = (h / 2) * w + w / 2;
                levels[middle] = json!({"level": 2});
                d["map"]["elevation"] = json!({"width": width, "height": height, "cells": levels});
            },
            "map grid dimensions disagree with its cells",
        ),
        (
            "a map wider than the supported maximum",
            |d| {
                let cell = d["map"]["grid"]["cells"][0].clone();
                d["map"]["grid"] = json!({"width": 300, "height": 1, "cells": vec![cell; 300]});
                // A coherent forgery: frames from the real map would
                // trip the consistency gate first and mask the size
                // gate this row exists to prove.
                d["map"]["extractor_frames"] = json!([]);
            },
            "the supported maximum is 256 per side",
        ),
        (
            "a vision table short a seat",
            |d| {
                d["vision"].as_array_mut().unwrap().pop();
            },
            "vision table does not match the player list",
        ),
        (
            "a truncated vision grid",
            |d| {
                d["vision"][0]["visible"]["cells"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            },
            "disagrees with the map dimensions",
        ),
        (
            "units out of id order",
            |d| d["units"][1]["id"] = d["units"][0]["id"].clone(),
            "units not strictly sorted by id",
        ),
        (
            "buildings out of id order",
            |d| d["buildings"][1]["id"] = d["buildings"][0]["id"].clone(),
            "buildings not strictly sorted by id",
        ),
        (
            "a unit counter behind a live unit",
            |d| d["next_unit_id"] = json!(1),
            "unit id counter behind a live unit",
        ),
        (
            "a building counter behind a live building",
            |d| d["next_building_id"] = json!(1),
            "building id counter behind a live building",
        ),
        (
            "a tick past the envelope",
            |d| d["tick"] = json!(u64::MAX),
            "tick beyond the sanity envelope",
        ),
        (
            "an elimination stamp past the envelope",
            |d| d["players"][0]["eliminated_at"] = json!(u64::MAX),
            "elimination stamp lies beyond the sanity envelope",
        ),
        (
            "an id counter past the envelope",
            |d| d["next_unit_id"] = json!(u32::MAX),
            "an id counter is beyond the sanity envelope",
        ),
        (
            "a march counter past the envelope",
            |d| d["next_march_id"] = json!(u32::MAX),
            "an id counter is beyond the sanity envelope",
        ),
        (
            "a walk on a march not yet issued",
            |d| {
                d["units"][0]["queue"] = json!([{
                    "order": "advance",
                    "goal": {"x": 6, "y": 2, "march": 0},
                }]);
            },
            "unit u0 walks with a march that was never issued to that order",
        ),
        (
            "an attack resuming a march not yet issued",
            |d| {
                d["next_march_id"] = json!(3);
                let victim = d["units"][2]["id"].clone();
                d["units"][0]["order"] = json!({
                    "order": "attack",
                    "target": {"kind": "unit", "id": victim},
                    "resume": {"hunt": {"x": 6, "y": 2, "march": 3}},
                });
            },
            "unit u0 walks with a march that was never issued to that order",
        ),
        (
            "a tending walk on a march",
            |d| {
                d["next_march_id"] = json!(1);
                d["units"][0]["queue"] =
                    json!([{"order": "tend", "goal": {"x": 6, "y": 2, "march": 0}}]);
            },
            "unit u0 walks with a march that was never issued to that order",
        ),
        (
            "an unload on a march",
            |d| {
                d["next_march_id"] = json!(1);
                d["units"][0]["queue"] = json!([{
                    "order": "unload",
                    "at": {"x": 6, "y": 2, "march": 0},
                }]);
            },
            "unit u0 walks with a march that was never issued to that order",
        ),
        (
            "a unit owned off the table",
            |d| d["units"][0]["player"] = json!(9),
            "unit u0 is owned by a player outside the table",
        ),
        (
            "a unit healthier than its kind can be",
            |d| d["units"][0]["hp"] = json!(999_999),
            "unit u0 carries hit points its kind cannot hold",
        ),
        (
            "a unit corpse that never got swept",
            |d| d["units"][0]["hp"] = json!(0),
            "unit u0 carries hit points its kind cannot hold",
        ),
        (
            "a unit work meter past the ceiling",
            |d| d["units"][0]["progress"] = json!(u32::MAX),
            "unit u0 carries a work meter past the ceiling",
        ),
        (
            "a cooldown on a weapon the harvester does not carry",
            |d| d["units"][0]["cooldowns"] = json!([5, 0]),
            "unit u0 carries a cooldown no weapon of its kind sets",
        ),
        (
            "an order queue past the cap",
            |d| d["units"][0]["queue"] = json!(vec![json!({"order": "idle"}); 33]),
            "unit u0 queues more orders than the cap allows",
        ),
        (
            "a harvester carrying an independent turret bearing",
            |d| d["units"][0]["turret_heading"] = json!(0),
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "negative motor speed",
            |d| d["units"][0]["motor"]["speed"] = json!({"bits": -1}),
            "unit u0 carries invalid ground motor speed",
        ),
        (
            "spades planted past their deployment",
            |d| d["units"][1]["motor"] = json!({"motor": "braced", "ticks": 255}),
            "unit u1 carries an invalid braced stance",
        ),
        (
            "a Bombard's gun swung off its hull",
            |d| d["units"][1]["motor"] = json!({"motor": "braced", "ticks": 1, "traverse": 1}),
            "unit u1 carries an invalid braced stance",
        ),
        (
            "a stall counter at its replan bound",
            |d| {
                d["units"][0]["motor"]["stall_ticks"] =
                    json!(aftermine_sim::stats::RULES.stall_replan_ticks);
            },
            "unit u0 carries an invalid stall counter",
        ),
        (
            "a danger retry no failed search could schedule",
            |d| d["units"][0]["worker"]["danger_retry_at"] = json!(u64::MAX),
            "unit u0 carries an invalid danger retry",
        ),
        (
            "a unit damaged at the tick that has yet to run",
            |d| d["units"][0]["damaged_at"] = d["tick"].clone(),
            "unit u0 was damaged at a tick that has not happened",
        ),
        (
            "harvest gear on a machine that never harvests",
            |d| d["units"][1]["worker"]["danger_retry_at"] = d["tick"].clone(),
            "unit u1 carries parts that do not match its kind",
        ),
        (
            "a unit shoved to the far end of the coordinate space",
            |d| d["units"][0]["pos"]["x"] = json!({"bits": i64::MAX}),
            "unit u0 names a coordinate outside the envelope",
        ),
        (
            "a walk routed through nonsense",
            |d| {
                d["units"][0]["path"] = json!({"goal": {"x": 1, "y": 1}, "waypoints": [{"x": i32::MAX, "y": 0}], "next": 0});
            },
            "unit u0 names a coordinate outside the envelope",
        ),
        (
            "cargo delivery to a foreign Foundry",
            |d| {
                let foreign = d["buildings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|b| b["player"] == json!(1) && b["kind"] == json!("foundry"))
                    .unwrap()["id"]
                    .clone();
                d["units"][0]["order"] =
                    json!({"order": "return_cargo", "foundry": foreign, "repair": false});
            },
            "unit u0 has an invalid cargo delivery",
        ),
        (
            "cargo delivery by a machine that carries none",
            |d| {
                let own = foundry_of(d, &json!(0));
                d["units"][1]["order"] =
                    json!({"order": "return_cargo", "foundry": own, "repair": false});
            },
            "unit u1 has an invalid cargo delivery",
        ),
        (
            "a rally onto a unit that left play",
            |d| d["buildings"][0]["rally"] = json!({"unit": 999}),
            "rallies to a unit that is gone or not its owner's",
        ),
        (
            "a rally onto another seat's unit",
            |d| {
                let owner = d["buildings"][0]["player"].clone();
                let foreign = d["units"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|u| u["player"] != owner)
                    .unwrap()["id"]
                    .clone();
                d["buildings"][0]["rally"] = json!({"unit": foreign});
            },
            "rallies to a unit that is gone or not its owner's",
        ),
        (
            "escort duty around an enemy unit",
            |d| {
                let enemy = d["units"][2]["id"].clone();
                d["units"][0]["order"] = json!({"order": "accompany", "unit": enemy});
            },
            "unit u0 has an invalid escort duty",
        ),
        (
            "an escort loop closed through a queued order",
            |d| {
                let (harvester, bombard) =
                    (d["units"][0]["id"].clone(), d["units"][1]["id"].clone());
                d["units"][0]["order"] = json!({"order": "accompany", "unit": bombard});
                d["units"][1]["queue"] = json!([{"order": "accompany", "unit": harvester}]);
            },
            "has an invalid escort duty",
        ),
        (
            "escort duty around itself",
            |d| {
                let own = d["units"][0]["id"].clone();
                d["units"][0]["order"] = json!({"order": "accompany", "unit": own});
            },
            "has an invalid escort duty",
        ),
        (
            "a torch without harvest gear",
            |d| {
                let harvester = d["units"][0]["id"].clone();
                d["units"][1]["order"] =
                    json!({"order": "accompany", "unit": harvester, "weld": harvester});
            },
            "has an invalid escort duty",
        ),
        (
            "an escort's fight resuming duty around an enemy unit",
            |d| {
                let enemy = d["units"][2]["id"].clone();
                d["units"][1]["order"] = json!({
                    "order": "attack",
                    "target": {"kind": "unit", "id": enemy},
                    "resume": {"accompany": enemy},
                });
            },
            "has an invalid escort duty",
        ),
        (
            "escort duty around an unminted unit",
            |d| d["units"][0]["order"] = json!({"order": "accompany", "unit": 999}),
            "unit u0 is ordered against an id the run never minted",
        ),
        (
            "a tending walk without harvest gear",
            |d| d["units"][1]["order"] = json!({"order": "tend", "goal": {"x": 6, "y": 2}}),
            "has an invalid tending walk",
        ),
        (
            "a tending weld on an enemy unit",
            |d| {
                let enemy = d["units"][2]["id"].clone();
                d["units"][0]["order"] = json!({"order": "tend", "goal": {"x": 6, "y": 2}, "weld": {"kind": "unit", "id": enemy}});
            },
            "unit u0 has an invalid tending walk",
        ),
        (
            "a tending weld on an enemy building",
            |d| {
                let enemy = foundry_of(d, &d["units"][2]["player"]);
                d["units"][0]["order"] = json!({
                    "order": "tend",
                    "goal": {"x": 6, "y": 2},
                    "weld": {"kind": "building", "id": enemy},
                });
            },
            "unit u0 has an invalid tending walk",
        ),
        (
            "a tending weld on the welder itself",
            |d| {
                let own = d["units"][0]["id"].clone();
                d["units"][0]["order"] = json!({"order": "tend", "goal": {"x": 6, "y": 2}, "weld": {"kind": "unit", "id": own}});
            },
            "has an invalid tending walk",
        ),
        (
            "a queued patrol leg already holding a patient",
            |d| {
                let bombard = d["units"][1]["id"].clone();
                d["units"][0]["looping"] = json!(true);
                d["units"][0]["order"] = json!({"order": "tend", "goal": {"x": 6, "y": 2}});
                d["units"][0]["queue"] = json!([{"order": "tend", "goal": {"x": 3, "y": 3}, "weld": {"kind": "unit", "id": bombard}}]);
            },
            "has an invalid tending walk",
        ),
        (
            "an idle post's trip with an order queued behind it",
            |d| {
                d["units"][0]["order"] = json!({"order": "tend", "goal": {"x": 6, "y": 2}});
                d["units"][0]["queue"] = json!([{"order": "run", "goal": {"x": 3, "y": 3}}]);
            },
            "has an invalid tending walk",
        ),
        (
            "a queued tending walk outside a patrol",
            |d| {
                d["units"][0]["order"] = json!({"order": "run", "goal": {"x": 6, "y": 2}});
                d["units"][0]["queue"] = json!([{"order": "tend", "goal": {"x": 3, "y": 3}}]);
            },
            "has an invalid tending walk",
        ),
        (
            "a tending weld on an unminted building",
            |d| {
                d["units"][0]["order"] = json!({
                    "order": "tend",
                    "goal": {"x": 6, "y": 2},
                    "weld": {"kind": "building", "id": 999},
                });
            },
            "unit u0 is ordered against an id the run never minted",
        ),
        (
            "a tending weld on an unminted unit",
            |d| {
                d["units"][0]["order"] = json!({"order": "tend", "goal": {"x": 6, "y": 2}, "weld": {"kind": "unit", "id": 999}});
            },
            "unit u0 is ordered against an id the run never minted",
        ),
        (
            "a tending walk whose endpoint is its own target",
            |d| {
                d["units"][0]["order"] = json!({
                    "order": "tend",
                    "goal": {"x": 6, "y": 2, "endpoint": {"x": 6, "y": 2}},
                });
            },
            "stores a slot or endpoint equal to its own goal",
        ),
        (
            "a retirement at a building that is no Crucible",
            |d| {
                let owner = d["units"][0]["player"].clone();
                let home = d["buildings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|b| b["player"] == owner && b["kind"] == json!("foundry"))
                    .unwrap()["id"]
                    .clone();
                d["units"][0]["order"] = json!({"order": "retire", "crucible": home});
            },
            "unit u0 has an invalid retirement",
        ),
        (
            "a landing pad for an airframe that cannot land",
            |d| {
                d["units"][0]["order"] =
                    json!({"order": "retire", "crucible": 0, "pad": {"x": 4, "y": 4}});
            },
            "has an invalid retirement",
        ),
        (
            "a retirement resting on a full meter",
            |d| {
                d["units"][0]["order"] = json!({"order": "retire", "crucible": 0});
                d["units"][0]["progress"] = json!(aftermine_sim::stats::RULES.retire_ticks);
            },
            "has an invalid retirement",
        ),
        (
            "a radar unfolding on a machine that carries none",
            |d| d["units"][0]["radar_deploy"] = json!(1),
            "unit u0 has an impossible radar deployment",
        ),
        (
            "a Scout order on a machine that does not scout",
            |d| {
                d["units"][0]["order"] = json!({"order": "scout", "tile": {"x": 3, "y": 3}});
            },
            "unit u0 scouts without being a scout",
        ),
        (
            "a harvest source outside its anchored work zone",
            |d| {
                d["units"][0]["order"]["node"] = json!({"x": 15, "y": 8});
            },
            "unit u0 names a harvest source outside its work zone",
        ),
        (
            "a walk storing its own target as its endpoint",
            |d| {
                d["units"][0]["queue"] = json!([{
                    "order": "hunt",
                    "goal": {"x": 6, "y": 2, "endpoint": {"x": 6, "y": 2}},
                }]);
            },
            "unit u0 stores a slot or endpoint equal to its own goal",
        ),
        (
            "an attack resuming toward its own target as its endpoint",
            |d| {
                let victim = d["units"][2]["id"].clone();
                d["units"][0]["order"] = json!({
                    "order": "attack",
                    "target": {"kind": "unit", "id": victim},
                    "resume": {"hunt": {"x": 6, "y": 2, "endpoint": {"x": 6, "y": 2}}},
                });
            },
            "unit u0 stores a slot or endpoint equal to its own goal",
        ),
        (
            "a walk slot on its own clicked tile",
            |d| {
                d["units"][0]["queue"] = json!([{
                    "order": "advance",
                    "goal": {"x": 6, "y": 2, "aim": {"slot": {"x": 6, "y": 2}}},
                }]);
            },
            "unit u0 stores a slot or endpoint equal to its own goal",
        ),
        (
            "a walk endpoint on its own slot",
            |d| {
                d["units"][0]["order"] = json!({
                    "order": "unload",
                    "at": {
                        "x": 6,
                        "y": 2,
                        "aim": {"slot": {"x": 7, "y": 2}},
                        "endpoint": {"x": 7, "y": 2},
                    },
                });
            },
            "unit u0 stores a slot or endpoint equal to its own goal",
        ),
        (
            "an order against an id the run never minted",
            |d| {
                d["units"][0]["order"] =
                    json!({"order": "attack", "target": {"kind": "unit", "id": 9_999}});
            },
            "unit u0 is ordered against an id the run never minted",
        ),
        (
            "a standing Foundry recast as an unverified blueprint",
            |d| d["buildings"][0]["phase"] = json!({"phase": "provisional"}),
            "building b0 has invalid provisional state",
        ),
        (
            "a building owned off the table",
            |d| d["buildings"][0]["player"] = json!(9),
            "building b0 is owned by a player outside the table",
        ),
        (
            "a building healthier than its kind can be",
            |d| d["buildings"][0]["hp"] = json!(999_999),
            "building b0 carries hit points its kind cannot hold",
        ),
        (
            "a training meter past the ceiling",
            |d| d["buildings"][0]["phase"] = json!({"phase": "built", "training": u32::MAX}),
            "building b0 carries a progress meter past its ceiling",
        ),
        (
            "an automatic upgrade past its tier timer",
            |d| {
                d["buildings"][3]["tier"] = json!(1);
                d["buildings"][3]["phase"] =
                    json!({"phase": "upgrading", "progress": 301, "prior_hp": 300});
            },
            "building b3 carries a progress meter past its ceiling",
        ),
        (
            "an upgrade whose cancel would restore more than the old rung holds",
            |d| {
                d["buildings"][3]["tier"] = json!(1);
                d["buildings"][3]["phase"] = json!({"phase": "upgrading", "prior_hp": 999_999});
            },
            "building b3 carries hit points its kind cannot hold",
        ),
        (
            "an upgrade that climbs to the base rung",
            |d| d["buildings"][3]["phase"] = json!({"phase": "upgrading", "prior_hp": 300}),
            "building b3 is in a phase its tier cannot hold",
        ),
        (
            "a construction site above the base rung",
            |d| {
                d["buildings"][3]["tier"] = json!(1);
                d["buildings"][3]["phase"] = json!({"phase": "site"});
            },
            "building b3 is in a phase its tier cannot hold",
        ),
        (
            "a production queue on an unfinished Fabricator",
            |d| {
                d["buildings"][2]["phase"] = json!({"phase": "site"});
                d["buildings"][2]["queue"] = json!(["lancer"]);
            },
            "building b2 queues a unit it could never train",
        ),
        (
            "a cooldown on a Foundry, which carries no weapon",
            |d| d["buildings"][0]["cooldown"] = json!(7),
            "building b0 carries a cooldown its weapon never sets",
        ),
        (
            "a defense focus against an id this run never minted",
            |d| {
                d["buildings"][3]["focus"] = json!({"kind": "unit", "id": 9_999});
            },
            "building b3 focuses an id the run never minted",
        ),
        (
            "a civilian building carrying a defense focus",
            |d| {
                d["buildings"][2]["focus"] = json!({"kind": "unit", "id": 2});
            },
            "building b2 carries an invalid defense focus",
        ),
        (
            "a production queue past the cap",
            |d| d["buildings"][0]["queue"] = json!(vec!["harvester"; RULES.queue_cap + 1]),
            "building b0 queues more units than the cap allows",
        ),
        (
            "a Foundry queuing a unit only the Fabricator trains",
            |d| d["buildings"][0]["queue"] = json!(["lancer"]),
            "building b0 queues a unit it could never train",
        ),
        (
            "an anchor at the far end of the coordinate space",
            |d| d["buildings"][0]["anchor"]["x"] = json!(i32::MAX),
            "building b0 names a coordinate outside the envelope",
        ),
        (
            "a rally point at the far end of the coordinate space",
            |d| d["buildings"][0]["rally"] = json!({"tile": {"x": -i32::MAX, "y": 0}}),
            "building b0 names a coordinate outside the envelope",
        ),
        (
            "salvage credited against a building nothing stripped",
            |d| d["buildings"][0]["salvage_credited"] = json!(50),
            "building b0 carries an incoherent salvage ledger",
        ),
        (
            "a tier past the kind's ladder",
            |d| d["buildings"][0]["tier"] = json!(9),
            "claims a tier its kind's ladder does not reach",
        ),
        (
            "two standing buildings on the same ground",
            |d| d["buildings"][1]["anchor"] = d["buildings"][0]["anchor"].clone(),
            "buildings b0 and b1 overlap",
        ),
        (
            "cargo aboard a machine with no sling",
            |d| {
                let rider = well_formed_rider(d);
                d["units"][0]["cargo"] = json!([rider]);
            },
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "an idle welding switch on a rider without harvest gear",
            |d| {
                let mut rider = well_formed_rider(d);
                rider["idle_weld_off"] = json!(true);
                make_transport(d);
                d["units"][0]["cargo"] = json!([rider]);
            },
            "carries parts that do not match its kind",
        ),
        (
            "a sling packed past its capacity",
            |d| {
                let rider = well_formed_rider(d);
                make_transport(d);
                d["units"][0]["cargo"] = json!(vec![rider; 5]);
            },
            "carries more cargo than its sling holds",
        ),
        (
            "a rider no sling can take",
            |d| {
                let mut rider = well_formed_rider(d);
                rider["kind"] = json!("kestrel");
                make_transport(d);
                d["units"][0]["cargo"] = json!([rider]);
            },
            "carries a rider that can never be carried",
        ),
        (
            "a dead rider in the hold",
            |d| {
                let mut rider = well_formed_rider(d);
                rider["hp"] = json!(0);
                make_transport(d);
                d["units"][0]["cargo"] = json!([rider]);
            },
            "carries a rider with impossible hp",
        ),
        (
            "an elimination stamped later than the present",
            |d| {
                d["players"][0]["eliminated_at"] = json!(1_000_000);
            },
            "elimination stamp lies in the future",
        ),
        (
            "a rider smuggling an oversized weapon cooldown",
            |d| {
                let mut rider = well_formed_rider(d);
                rider["cooldowns"] = json!([4_000_000_000u32, 0]);
                make_transport(d);
                d["units"][0]["cargo"] = json!([rider]);
            },
            "carries a rider with impossible weapon cooldowns",
        ),
        (
            "point-defense charges on a kind without point defense",
            |d| d["units"][0]["point_defense"] = json!({"charges": 1}),
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "a Mantle without its point defense",
            |d| {
                make_mantle(d, json!(null));
                d["units"][0]
                    .as_object_mut()
                    .expect("unit is a map")
                    .remove("point_defense");
            },
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "a point defender holding more charges than its kind",
            |d| make_mantle(d, json!({"charges": 4})),
            "unit u0 holds impossible point-defense charges",
        ),
        (
            "a full point defender counting toward another charge",
            |d| make_mantle(d, json!({"charges": 3, "recharge": 1})),
            "unit u0 holds impossible point-defense charges",
        ),
        (
            "a recharge counter at a full recharge",
            |d| make_mantle(d, json!({"charges": 1, "recharge": 60})),
            "unit u0 holds impossible point-defense charges",
        ),
        (
            "gun bearings on a kind without mounted guns",
            |d| d["units"][0]["mounts"] = json!({"bearings": [0, 0]}),
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "a Roc without its mounted guns",
            |d| {
                make_roc(d, json!(null));
                d["units"][0]
                    .as_object_mut()
                    .expect("unit is a map")
                    .remove("mounts");
            },
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "a drone bay on a kind without one",
            |d| d["units"][0]["bay"] = json!({"autofill": true}),
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "a bay holding more drones than it admits",
            |d| {
                make_roc(d, json!({"bearings": [224, 32]}));
                d["units"][0]["bay"] = json!({"docked": 7, "autofill": true});
            },
            "unit u0 holds an impossible drone bay",
        ),
        (
            "a bay building with nothing ordered",
            |d| {
                make_roc(d, json!({"bearings": [224, 32]}));
                d["units"][0]["bay"] = json!({"progress": 5, "autofill": true});
            },
            "unit u0 holds an impossible drone bay",
        ),
        (
            "a bay on alert past any threat's recall",
            |d| {
                make_roc(d, json!({"bearings": [224, 32]}));
                d["units"][0]["bay"] = json!({"alert": 61, "autofill": true});
            },
            "unit u0 holds an impossible drone bay",
        ),
        (
            "a drone flying for no host at all",
            |d| make_drone(d, None),
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "a drone whose host has left play",
            |d| make_drone(d, Some(999)),
            "drone u0 has no host to fly for",
        ),
        (
            "a gun aimed into its blind quarter",
            |d| make_roc(d, json!({"bearings": [96, 32]})),
            "unit u0 holds impossible gun bearings",
        ),
        (
            "an idle facing held past the kind's hold",
            |d| {
                make_roc(
                    d,
                    json!({"bearings": [224, 32], "facing": {"facing": "holding", "ticks": 61}}),
                );
            },
            "unit u0 holds impossible gun bearings",
        ),
        (
            "a carried Mantle without its point defense",
            |d| carry_mantle(d, None),
            "carries parts that do not match its kind",
        ),
        (
            "a carried point defender holding impossible charges",
            |d| carry_mantle(d, Some(json!({"charges": 9}))),
            "holds impossible point-defense charges",
        ),
        (
            "extractor frames out of canonical order",
            |d| {
                // A duplicated anchor is the smallest ordering forgery:
                // fog and bot views copy this list as canonical map
                // knowledge, so one semantic map must not get two shapes.
                let frame = d["map"]["extractor_frames"][0].clone();
                d["map"]["extractor_frames"] = json!([frame.clone(), frame]);
            },
            "map grid dimensions disagree with its cells",
        ),
        (
            "a rider whose id walks the world too",
            |d| {
                let mut rider = well_formed_rider(d);
                rider["id"] = d["units"][1]["id"].clone();
                make_transport(d);
                d["units"][0]["cargo"] = json!([rider]);
            },
            "aliased between the world and a cargo hold",
        ),
        (
            "a shell fired by a seat off the table",
            |d| {
                d["shells"].as_array_mut().unwrap().insert(
                    0,
                    shell(&json!({"kind": "unit", "id": 1}), 9, 4_294_967_296),
                );
            },
            "shell 0 is owned by a player outside the table",
        ),
        (
            "a shell aimed at the far end of the coordinate space",
            |d| {
                d["shells"]
                    .as_array_mut()
                    .unwrap()
                    .insert(0, shell(&json!({"kind": "unit", "id": 1}), 0, i64::MAX));
            },
            "shell 0 names a coordinate outside the envelope",
        ),
        (
            "a shell fired by an id the run never minted",
            |d| {
                d["shells"].as_array_mut().unwrap().insert(
                    0,
                    shell(&json!({"kind": "building", "id": 9_999}), 0, 4_294_967_296),
                );
            },
            "shell 0 was fired by an id the run never minted",
        ),
        (
            "a shell that lands before it launched",
            |d| {
                let mut projectile = shell(&json!({"kind": "unit", "id": 1}), 0, 4_294_967_296);
                projectile["launched_at"] = json!(41);
                d["shells"].as_array_mut().unwrap().insert(0, projectile);
            },
            "shell 0 lands before it launched",
        ),
        (
            "an overflowing contact identity counter",
            |d| d["vision"][0]["tracking"]["next_id"] = json!(u32::MAX),
            "player p0 has invalid contact tracking",
        ),
        (
            "a memory of a building owned off the table",
            |d| d["vision"][0]["ghosts"] = json!([ghost(9, 12, 5)]),
            "player p0 remembers a building owned outside the table",
        ),
        (
            "a memory of one's own building",
            |d| d["vision"][0]["ghosts"] = json!([ghost(0, 12, 5)]),
            "player p0 remembers a building of their own team",
        ),
        (
            "a memory anchored at the far end of the coordinate space",
            |d| d["vision"][0]["ghosts"] = json!([ghost(1, i32::MAX, 5)]),
            "player p0 remembers a building outside the envelope",
        ),
        (
            "a memory of a tier past its kind's ladder",
            |d| {
                let mut memory = ghost(1, 12, 5);
                memory["tier"] = json!(3);
                d["vision"][0]["ghosts"] = json!([memory]);
            },
            "player p0 remembers a building at a tier its ladder does not reach",
        ),
        (
            "a memory with more hit points than its tier holds",
            |d| {
                let mut memory = ghost(1, 12, 5);
                memory["hp"] = json!(351);
                d["vision"][0]["ghosts"] = json!([memory]);
            },
            "player p0 remembers a building with impossible hit points",
        ),
        (
            "a memory with no hit points",
            |d| {
                let mut memory = ghost(1, 12, 5);
                memory["hp"] = json!(0);
                d["vision"][0]["ghosts"] = json!([memory]);
            },
            "player p0 remembers a building with impossible hit points",
        ),
        (
            "memories out of canonical order",
            |d| d["vision"][0]["ghosts"] = json!([ghost(1, 3, 9), ghost(1, 3, 2)]),
            "player p0 remembers buildings out of canonical order",
        ),
        (
            "a radar blip at the far end of the coordinate space",
            |d| {
                d["vision"][0]["contacts"] =
                    json!([{"tile": {"x": i32::MIN, "y": 0}, "domain": "ground"}]);
            },
            "player p0 holds a radar contact outside the envelope",
        ),
        (
            "radar blips out of canonical order",
            |d| {
                d["vision"][0]["contacts"] = json!([
                    {"tile": {"x": 1, "y": 4}, "domain": "ground"},
                    {"tile": {"x": 3, "y": 3}, "domain": "ground"},
                ]);
            },
            "player p0 holds radar contacts out of canonical order",
        ),
        (
            "an air blip listed before the ground blip on its tile",
            |d| {
                d["vision"][0]["contacts"] = json!([
                    {"tile": {"x": 3, "y": 3}, "domain": "air"},
                    {"tile": {"x": 3, "y": 3}, "domain": "ground"},
                ]);
            },
            "player p0 holds radar contacts out of canonical order",
        ),
        (
            "a track of a ground machine that claims to fly",
            |d| d["vision"][0]["tracking"]["tracks"][0]["domain"] = json!("air"),
            "player p0 has invalid contact tracking",
        ),
        (
            "more recent impact sites than the bounded memory permits",
            |d| {
                d["vision"][0]["salvage_incidents"] = json!(
                    (0..=aftermine_sim::stats::HARVEST_INCIDENT_CAP)
                        .map(|x| incident(i32::try_from(x).unwrap(), 3, 100))
                        .collect::<Vec<_>>()
                );
            },
            "player p0 holds more salvage incidents than the cap allows",
        ),
        (
            "a recent impact site at the far end of the coordinate space",
            |d| {
                d["vision"][0]["salvage_incidents"] = json!([incident(i32::MAX, 3, 100)]);
            },
            "player p0 remembers a salvage incident outside the envelope",
        ),
        (
            "an impact site that expired before the current tick",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["salvage_incidents"] = json!([incident(3, 3, 99)]);
            },
            "player p0 carries an expired salvage incident in an active match",
        ),
        (
            "a recent impact expiry beyond the state's memory horizon",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["salvage_incidents"] = json!([incident(
                    3,
                    3,
                    101 + aftermine_sim::stats::RULES.harvest_incident_memory_ticks
                )]);
            },
            "player p0 carries a salvage incident expiry beyond its memory horizon",
        ),
        (
            "recent impact sites out of canonical order",
            |d| {
                d["vision"][0]["salvage_incidents"] =
                    json!([incident(2, 4, 100), incident(4, 3, 100)]);
            },
            "player p0 holds salvage incidents out of canonical order",
        ),
        (
            "two points of fire on one tile out of canonical order",
            |d| {
                d["vision"][0]["salvage_incidents"] =
                    json!([incident_from(4, 3, 6, 100), incident_from(4, 3, 2, 100)]);
            },
            "player p0 holds salvage incidents out of canonical order",
        ),
        (
            "more remembered shell impacts than the bounded memory permits",
            |d| {
                d["vision"][0]["shell_impacts"] = json!(
                    (0..=aftermine_sim::stats::SHELL_IMPACT_CAP)
                        .map(|x| incident(i32::try_from(x).unwrap(), 3, 100))
                        .collect::<Vec<_>>()
                );
            },
            "player p0 remembers more shell impacts than the cap allows",
        ),
        (
            "a shell impact at the far end of the coordinate space",
            |d| {
                d["vision"][0]["shell_impacts"] = json!([incident(i32::MAX, 3, 100)]);
            },
            "player p0 remembers a shell impact outside the envelope",
        ),
        (
            "a shell impact that expired before the current tick",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["shell_impacts"] = json!([incident(3, 3, 99)]);
            },
            "player p0 remembers an expired shell impact in an active match",
        ),
        (
            "a shell impact expiry beyond the state's memory horizon",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["shell_impacts"] = json!([incident(
                    3,
                    3,
                    101 + aftermine_sim::stats::RULES.shell_impact_memory_ticks
                )]);
            },
            "player p0 remembers a shell impact expiring beyond its memory horizon",
        ),
        (
            "shell impacts out of canonical order",
            |d| {
                d["vision"][0]["shell_impacts"] = json!([incident(2, 4, 100), incident(4, 3, 100)]);
            },
            "player p0 remembers shell impacts out of canonical order",
        ),
        (
            "one shell impact tile remembered twice from one point",
            |d| {
                d["vision"][0]["shell_impacts"] = json!([incident(4, 3, 100), incident(4, 3, 120)]);
            },
            "player p0 remembers shell impacts out of canonical order",
        ),
        (
            "more downed shells than the bounded memory permits",
            |d| {
                d["vision"][0]["downed_shells"] = json!(
                    (0..=aftermine_sim::stats::DOWNED_SHELL_CAP)
                        .map(|x| incident(i32::try_from(x).unwrap(), 3, 100))
                        .collect::<Vec<_>>()
                );
            },
            "player p0 remembers more downed shells than the cap allows",
        ),
        (
            "a downed shell at the far end of the coordinate space",
            |d| {
                d["vision"][0]["downed_shells"] = json!([incident(i32::MAX, 3, 100)]);
            },
            "player p0 remembers a downed shell outside the envelope",
        ),
        (
            "a downed shell that expired before the current tick",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["downed_shells"] = json!([incident(3, 3, 99)]);
            },
            "player p0 remembers an expired downed shell in an active match",
        ),
        (
            "a downed shell expiry beyond the state's memory horizon",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["downed_shells"] = json!([incident(
                    3,
                    3,
                    101 + aftermine_sim::stats::RULES.downed_shell_memory_ticks
                )]);
            },
            "player p0 remembers a downed shell expiring beyond its memory horizon",
        ),
        (
            "downed shells out of canonical order",
            |d| {
                d["vision"][0]["downed_shells"] = json!([incident(2, 4, 100), incident(4, 3, 100)]);
            },
            "player p0 remembers downed shells out of canonical order",
        ),
        (
            "more rounds out of the fog than the bounded memory permits",
            |d| {
                d["vision"][0]["fog_shots"] = json!(
                    (0..=aftermine_sim::stats::FOG_SHOT_CAP)
                        .map(|x| fog_shot(i32::try_from(x).unwrap(), 3, 100))
                        .collect::<Vec<_>>()
                );
            },
            "player p0 remembers more rounds out of the fog than the cap allows",
        ),
        (
            "a round out of the fog landing at the far end of the coordinate space",
            |d| {
                d["vision"][0]["fog_shots"] = json!([fog_shot(i32::MAX, 3, 100)]);
            },
            "player p0 remembers a round out of the fog outside the envelope",
        ),
        (
            "a round out of the fog entering sight at the far end of the coordinate space",
            |d| {
                let mut shot = fog_shot(3, 3, 100);
                shot["entry"] = json!({"x": i32::MAX, "y": 3});
                d["vision"][0]["fog_shots"] = json!([shot]);
            },
            "player p0 remembers a round out of the fog outside the envelope",
        ),
        (
            "a round out of the fog that expired before the current tick",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["fog_shots"] = json!([fog_shot(3, 3, 99)]);
            },
            "player p0 remembers an expired round out of the fog in an active match",
        ),
        (
            "a round out of the fog expiring beyond the state's memory horizon",
            |d| {
                d["tick"] = json!(100);
                d["vision"][0]["fog_shots"] = json!([fog_shot(
                    3,
                    3,
                    101 + aftermine_sim::stats::RULES.fog_shot_memory_ticks
                )]);
            },
            "player p0 remembers a round out of the fog expiring beyond its memory horizon",
        ),
        (
            "rounds out of the fog out of canonical order",
            |d| {
                d["vision"][0]["fog_shots"] = json!([fog_shot(2, 4, 100), fog_shot(4, 3, 100)]);
            },
            "player p0 remembers rounds out of the fog out of canonical order",
        ),
        (
            "one round out of the fog remembered twice",
            |d| {
                d["vision"][0]["fog_shots"] = json!([fog_shot(4, 3, 100), fog_shot(4, 3, 120)]);
            },
            "player p0 remembers rounds out of the fog out of canonical order",
        ),
        (
            "a parked harvester, which cannot land",
            |d| d["units"][0]["motor"] = json!({"motor": "landed"}),
            "unit u0 carries parts that do not match its kind",
        ),
        (
            "a landed airframe resting off its tile center",
            |d| {
                make_landed(d);
                d["units"][0]["pos"]["x"] = json!({"bits": chassis::fx::Fx::lit("4.95").to_bits()});
            },
            "is landed off its tile center",
        ),
        (
            "a landed airframe holding a path",
            |d| {
                make_landed(d);
                d["units"][0]["path"] =
                    json!({"goal": {"x": 4, "y": 4}, "waypoints": [{"x": 4, "y": 4}], "next": 0});
            },
            "is landed but holds a path",
        ),
        (
            "a landed airframe parked facing into a corner",
            |d| {
                make_landed(d);
                d["units"][0]["pos"] = json!({
                    "x": {"bits": chassis::fx::Fx::lit("1.5").to_bits()},
                    "y": {"bits": chassis::fx::Fx::lit("1.5").to_bits()},
                });
                d["units"][0]["heading"] = json!(160);
            },
            "is landed on a heading it cannot fly out of",
        ),
        (
            "a landed airframe resting on the rock rim",
            |d| {
                make_landed(d);
                d["units"][0]["pos"] = json!({
                    "x": {"bits": chassis::fx::Fx::lit("0.5").to_bits()},
                    "y": {"bits": chassis::fx::Fx::lit("4.5").to_bits()},
                });
                d["units"][0]["heading"] = json!(64);
            },
            "is landed on ground it cannot stand on",
        ),
        (
            "two airframes parked inside each other",
            |d| {
                make_landed(d);
                let id = d["units"][1]["id"].clone();
                d["units"][1] = d["units"][0].clone();
                d["units"][1]["id"] = id;
            },
            "are parked inside each other",
        ),
        (
            "a magazine on a building that stores no rounds",
            |d| d["buildings"][0]["magazine"] = json!({"autofill": true}),
            "carries an invalid magazine",
        ),
        (
            "a Spire without its magazine",
            |d| {
                *d = strike();
                let spire = kind_index(d, "spire");
                d["buildings"][spire]
                    .as_object_mut()
                    .unwrap()
                    .remove("magazine");
            },
            "carries an invalid magazine",
        ),
        (
            "rounds past the magazine's capacity",
            |d| {
                *d = strike();
                let spire = kind_index(d, "spire");
                d["buildings"][spire]["magazine"]["loaded"] = json!(1);
                d["buildings"][spire]["magazine"]["ordered"] = json!(1);
            },
            "carries an invalid magazine",
        ),
        (
            "assembly progress with nothing ordered",
            |d| {
                *d = strike();
                let lattice = kind_index(d, "lattice");
                d["buildings"][lattice]["magazine"]["ordered"] = json!(0);
            },
            "carries an invalid magazine",
        ),
        (
            "a held strike with nothing loaded",
            |d| {
                *d = strike();
                let spire = kind_index(d, "spire");
                d["buildings"][spire]["launcher"]["target"] = json!({"x": 3, "y": 3});
            },
            "carries an invalid launch deck",
        ),
        (
            "a deck standing ready with no strike",
            |d| {
                *d = strike();
                let spire = kind_index(d, "spire");
                d["buildings"][spire]["launcher"]["ready"] = json!(3);
            },
            "carries an invalid launch deck",
        ),
        (
            "a deck ready past the tick it fires on",
            |d| {
                *d = strike();
                let spire = kind_index(d, "spire");
                d["buildings"][spire]["magazine"]["loaded"] = json!(1);
                d["buildings"][spire]["launcher"]["target"] = json!({"x": 3, "y": 3});
                d["buildings"][spire]["launcher"]["ready"] = json!(12);
            },
            "carries an invalid launch deck",
        ),
        (
            "a gun bearing on a building that fires nothing",
            |d| {
                let foundry = kind_index(d, "foundry");
                d["buildings"][foundry]["gun_heading"] = json!(3);
            },
            "has a gun bearing that does not match its kind",
        ),
        (
            "a Turret without its gun bearing",
            |d| {
                let turret = kind_index(d, "turret");
                d["buildings"][turret]
                    .as_object_mut()
                    .unwrap()
                    .remove("gun_heading");
            },
            "has a gun bearing that does not match its kind",
        ),
        (
            "a launch deck on a battery",
            |d| {
                *d = strike();
                let lattice = kind_index(d, "lattice");
                d["buildings"][lattice]["launcher"] = json!({"heading": 3});
            },
            "carries an invalid launch deck",
        ),
        (
            "two warheads under one id",
            |d| {
                *d = strike();
                let twin = d["warheads"][0].clone();
                d["warheads"].as_array_mut().unwrap().push(twin);
            },
            "warheads are out of id order",
        ),
        (
            "a warhead id the counter never reached",
            |d| {
                *d = strike();
                d["next_warhead_id"] = json!(0);
            },
            "a warhead id is at or past the warhead counter",
        ),
        (
            "a warhead launched by a seat outside the table",
            |d| {
                *d = strike();
                d["warheads"][0]["player"] = json!(9);
            },
            "warhead 0 is owned by a player outside the table",
        ),
        (
            "a warhead that lands later than its line takes",
            |d| {
                *d = strike();
                let arrival = d["warheads"][0]["arrival"].as_u64().unwrap();
                d["warheads"][0]["arrival"] = json!(arrival + 5);
            },
            "has an impossible flight",
        ),
        (
            "a warhead still flying after the match is decided",
            |d| {
                *d = strike();
                d["result"] = json!({"outcome": "victory", "team": 0});
            },
            "has an impossible flight",
        ),
        (
            "a track held past full exposure",
            |d| {
                *d = strike();
                d["vision"][1]["warheads"][0]["exposure"] = json!(61);
            },
            "holds impossible warhead tracks",
        ),
        (
            "a seat tracking its own warhead",
            |d| {
                *d = strike();
                d["vision"][0]["warheads"] = d["vision"][1]["warheads"].clone();
            },
            "holds impossible warhead tracks",
        ),
        (
            "a fifth worker on a full cradle",
            |d| {
                *d = cradle();
                let units = d["units"].as_array().unwrap();
                let excavators: Vec<usize> = (0..units.len())
                    .filter(|&i| units[i]["kind"] == json!("excavator"))
                    .collect();
                let order = d["units"][excavators[0]]["order"].clone();
                d["units"][excavators[4]]["order"] = order;
            },
            "holds more crew than it admits",
        ),
        (
            "a cradle standing finished",
            |d| {
                *d = cradle();
                let cradle = kind_index(d, "maw_cradle");
                d["buildings"][cradle]["phase"] = json!({"phase": "built"});
            },
            "is in a phase its tier cannot hold",
        ),
    ];

    // Enum-level coverage: every fragment names exactly one row, and every
    // row is named by at least one fragment. Ids differ between fixtures
    // (whichever entity the poke hits) and examples (always entity 0), so
    // the match ignores digits and anchors on the words.
    let examples = checklist();
    let no_digits = |s: &str| s.replace(|c: char| c.is_ascii_digit(), "");
    let mut covered = vec![false; examples.len()];
    for (label, _, expected) in &fixtures {
        let rows: Vec<usize> = examples
            .iter()
            .enumerate()
            .filter(|(_, e)| no_digits(&e.to_string()).contains(&no_digits(expected)))
            .map(|(i, _)| i)
            .collect();
        let [row] = rows[..] else {
            let messages: Vec<String> = rows.iter().map(|&i| examples[i].to_string()).collect();
            panic!(
                "{label}: fragment '{expected}' must match exactly one checklist row, not {messages:?}"
            );
        };
        covered[row] = true;
    }
    if let Some(row) = covered.iter().position(|c| !c) {
        panic!(
            "checklist row {row} ({}) has no forgery fixture",
            examples[row]
        );
    }

    let base = snapshot();
    for (label, poke, expected) in fixtures {
        let mut forged = base.clone();
        poke(&mut forged);
        let message = refusal(forged);
        assert!(
            message.contains(expected),
            "{label}: expected a refusal naming '{expected}', got '{message}'"
        );
    }
}

/// Every coordinate a unit's current or queued order names stays inside the
/// envelope, whatever kind of order holds it.
#[test]
fn every_order_coordinate_is_bounded_by_the_envelope() {
    let base = snapshot();
    let victim = base["units"][2]["id"].clone();
    let mut harvest = base["units"][0]["order"].clone();
    harvest["anchor"] = json!({"x": i32::MAX, "y": 0});
    let far = [
        ("order", harvest),
        (
            "order",
            json!({"order": "tend", "goal": {"x": i32::MIN, "y": 2}}),
        ),
        (
            "order",
            json!({
                "order": "run",
                "goal": {"x": 3, "y": 3, "endpoint": {"x": i32::MAX, "y": 3}},
            }),
        ),
        (
            "queue",
            json!([{"order": "unload", "at": {"x": 3, "y": i32::MIN}}]),
        ),
        (
            "order",
            json!({
                "order": "attack",
                "target": {"kind": "unit", "id": victim},
                "resume": {"hunt": {"x": 3, "y": 3, "endpoint": {"x": 3, "y": i32::MIN}}},
            }),
        ),
        (
            "order",
            json!({
                "order": "run",
                "goal": {"x": 3, "y": 3, "aim": {"slot": {"x": i32::MAX, "y": 3}}},
            }),
        ),
        (
            "order",
            json!({
                "order": "attack",
                "target": {"kind": "unit", "id": victim},
                "resume": {"hunt": {"x": 3, "y": 3, "aim": {"slot": {"x": 3, "y": i32::MIN}}}},
            }),
        ),
        (
            "queue",
            json!([{
                "order": "land",
                "goal": {"x": 6, "y": 2},
                "from": {"x": i32::MIN, "y": 2},
            }]),
        ),
    ];
    for (field, order) in far {
        let mut forged = base.clone();
        forged["units"][0][field] = order.clone();
        let message = refusal(forged);
        assert!(
            message.contains("unit u0 names a coordinate outside the envelope"),
            "{order}: {message}"
        );
    }
}

#[test]
fn the_ghost_sort_key_carries_the_owner() {
    // Two hostile seats can leave memories under the same corner, which
    // is why the canonical key (y, x, owner, kind) carries the owner.
    let mut scenario = arena();
    scenario.map[1] = "#1...............3.#".into();
    let mut third = scenario.players[1].clone();
    third.name = "Third".into();
    scenario.players.push(third);
    let mut base = doc(&scenario.build().unwrap());
    base["vision"][0]["ghosts"] = json!([ghost(1, 6, 6), ghost(2, 6, 6)]);
    serde_json::from_value::<State>(base.clone()).expect("owner-ordered memories are canonical");
    base["vision"][0]["ghosts"] = json!([ghost(2, 6, 6), ghost(1, 6, 6)]);
    assert!(
        refusal(base).contains("out of canonical order"),
        "the owner is part of the key, so reversing it breaks the order"
    );
}

#[test]
fn the_ghost_sort_key_carries_the_kind_and_admits_no_tie() {
    // One seat can leave two memories under one corner too: a buried
    // charge's and the wider structure built from that corner.
    let mut base = doc(&arena().build().unwrap());
    let memory = |kind: BuildingKind| {
        json!({
            "kind": kind,
            "owner": 1,
            "anchor": {"x": 6, "y": 6},
            "hp": kind.base_stats().max_hp,
        })
    };
    let (fabricator, charge) = (
        memory(BuildingKind::Fabricator),
        memory(BuildingKind::ScuttleCharge),
    );
    base["vision"][0]["ghosts"] = json!([fabricator, charge]);
    serde_json::from_value::<State>(base.clone()).expect("kind-ordered memories are canonical");
    base["vision"][0]["ghosts"] = json!([charge, fabricator]);
    assert!(
        refusal(base.clone()).contains("out of canonical order"),
        "the kind is part of the key, so reversing it breaks the order"
    );
    base["vision"][0]["ghosts"] = json!([charge, charge]);
    assert!(
        refusal(base).contains("out of canonical order"),
        "a repeated memory has no place in a total order"
    );
}

#[test]
fn a_ticked_state_survives_a_json_round_trip() {
    let mut state = arena().build().unwrap();
    run(&mut state, 300);
    let restored: State =
        serde_json::from_str(&serde_json::to_string(&state).unwrap()).expect("a real state loads");
    assert_eq!(restored.hash(), state.hash(), "the round trip is exact");
}

/// The reachable-state half, narrow form: a run that deliberately drives
/// the verbs a bot rarely reaches (construction, welding, stripping,
/// patrol, artillery in flight), checked on every tick. A row tighter than
/// reality fails here on the tick it becomes wrong.
#[test]
fn a_full_verb_run_stays_valid_every_tick() {
    let mut scenario = arena();
    scenario.units.extend([
        UnitSpec {
            player: 0,
            kind: UnitKind::Condor,
            x: 2,
            y: 9,
        },
        UnitSpec {
            player: 0,
            kind: UnitKind::Sentinel,
            x: 2,
            y: 6,
        },
    ]);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Crucible,
        x: 15,
        y: 1,
    });
    let mut state = scenario.build().unwrap();
    let (harvester, bombard, sentinel, stray, condor, walker) = (
        state.units()[0].id,
        state.units()[1].id,
        state.units()[2].id,
        state.units()[3].id,
        state.units()[4].id,
        state.units()[5].id,
    );
    let fabricator = BuildingId(state.buildings()[2].id.0);
    let tile = chassis::grid::TilePos::new;

    let script: Vec<(u32, Vec<PlayerCommand>)> = vec![
        (
            0,
            vec![
                cmd(0, orders::harvest([harvester], tile(5, 3))),
                cmd(0, orders::hunt([bombard], tile(13, 6))),
                cmd(
                    1,
                    orders::patrol([sentinel], [tile(15, 3), tile(15, 7), tile(13, 6)]),
                ),
                cmd(0, orders::train(fabricator, UnitKind::Lancer)),
                // Its owner has never seen this tile, so the goal waits for
                // exposure and then takes a slot beside the turret site
                // placed there at tick 40.
                cmd(1, orders::run([stray], tile(3, 4))),
                // In handoff reach and well clear of every enemy, so the
                // flight hands over to a landing at once.
                cmd(0, orders::run([condor], tile(6, 6))),
            ],
        ),
        (
            40,
            vec![
                // Explored, so the goal resolves to the open tile at issue;
                // the site placed right after covers it before the walker
                // arrives, so the walk ends beside it.
                cmd(0, orders::run([walker], tile(3, 4))),
                cmd(
                    0,
                    orders::build([harvester], BuildingKind::Turret, tile(3, 4)),
                ),
            ],
        ),
        (
            120,
            vec![cmd(
                0,
                orders::set_rally(fabricator, Some(aftermine_sim::Rally::Tile(tile(5, 3)))),
            )],
        ),
        (420, vec![cmd(0, orders::salvage([harvester], fabricator))]),
        (520, vec![cmd(0, orders::repair([harvester], fabricator))]),
        (700, vec![cmd(0, orders::accompany([walker], harvester))]),
        // The parked bomber lifts off, lands beside the Crucible, and is
        // taken apart there.
        (
            600,
            vec![cmd(
                0,
                Command::Retire {
                    units: vec![condor],
                    queue: false,
                },
            )],
        ),
    ];

    let (mut saw_shell, mut saw_site, mut saw_strip, mut saw_weld) = (false, false, false, false);
    let (mut saw_haul, mut saw_short) = (false, false);
    let (mut saw_pending, mut saw_handoff, mut saw_escort, mut saw_retired) =
        (false, false, false, false);
    let mut last_hp = state.building(fabricator).map(|b| b.hp);
    for tick in 0..1_200u32 {
        let commands = script
            .iter()
            .find(|(at, _)| *at == tick)
            .map(|(_, c)| c.clone())
            .unwrap_or_default();
        let report = state.tick(&commands);
        state.validate_invariants().unwrap_or_else(|err| {
            panic!("tick {tick} produced a state the validator refuses: {err}")
        });
        saw_short |= report.events.iter().any(|event| {
            matches!(
                event,
                aftermine_sim::Event::OrderStalled {
                    unit,
                    reason: aftermine_sim::StallReason::NoRoute,
                    ..
                } if *unit == walker
            )
        });
        saw_pending |= state.unit(stray).is_some_and(
            |u| matches!(u.order, aftermine_sim::Order::Run { goal } if goal.is_pending()),
        );
        saw_handoff |= state.unit(condor).is_some_and(
            |u| matches!(u.order, aftermine_sim::Order::Land { from, .. } if from == Some(tile(6, 6))),
        );
        saw_escort |= state.unit(walker).is_some_and(|u| {
            aftermine_sim::Order::Accompany {
                unit: harvester,
                weld: None,
            } == u.order
        });
        saw_retired |= report.events.iter().any(
            |event| matches!(event, aftermine_sim::Event::UnitRetired { unit, .. } if *unit == condor),
        );
        saw_shell |= !state.shells().is_empty();
        saw_haul |= state.units().iter().any(|u| u.carrying() > 0);
        saw_site |= state.buildings().iter().any(|b| !b.built());
        let hp = state.building(fabricator).map(|b| b.hp);
        saw_strip |= matches!((last_hp, hp), (Some(was), Some(now)) if now < was);
        saw_weld |= matches!((last_hp, hp), (Some(was), Some(now)) if now > was);
        last_hp = hp;
    }
    // The script really did reach the interesting shapes.
    assert!(saw_shell, "premise: artillery was airborne");
    assert!(saw_haul, "premise: scrap was hauled");
    assert!(saw_site, "premise: a site stood unfinished");
    assert!(saw_strip, "premise: the Fabricator was stripped");
    assert!(saw_weld, "premise: the Fabricator was welded back");
    assert!(saw_short, "premise: a walk ended short of a covered goal");
    assert!(
        saw_pending,
        "premise: a walk waited for its click to be seen"
    );
    assert!(saw_handoff, "premise: a flight handed over to a landing");
    assert!(saw_escort, "premise: a unit escorted another");
    assert!(
        saw_retired,
        "premise: a bomber was taken apart at a Crucible"
    );
    assert!(
        state
            .building(fabricator)
            .is_some_and(|b| b.salvage_drained > 0 && b.salvage_credited > 0),
        "premise: the salvage ledger carries a real entry"
    );
}

#[test]
fn an_off_map_ground_unit_with_an_unreachable_move_ticks_without_panicking() {
    use chassis::fx::{Fx, Vec2Fx};
    let mut base = snapshot();
    // The accepted coordinate envelope reaches well past the map, so a
    // body out there is a legal state that the endpoint scan must survive.
    base["units"][0]["pos"] =
        serde_json::to_value(Vec2Fx::new(Fx::from_num(-300), Fx::from_num(4))).unwrap();
    base["units"][0]["order"] = json!({"order": "run", "goal": {"x": 6, "y": 2}});
    base["units"][0]["queue"] = json!([{"order": "run", "goal": {"x": -2_000, "y": 2_000}}]);
    for key in ["path", "leash", "stall_ticks", "drive_speed"] {
        base["units"][0].as_object_mut().unwrap().remove(key);
    }
    let mut state: State = serde_json::from_value(base).expect("an off-map body is legal");
    let stray = state.units()[0].id;
    let mut reports = 0;
    for _ in 0..5 {
        let report = state.tick(&[]);
        state.validate_invariants().unwrap();
        reports += report
            .events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    aftermine_sim::Event::OrderStalled {
                        unit,
                        reason: aftermine_sim::StallReason::NoRoute,
                        ..
                    } if *unit == stray
                )
            })
            .count();
    }
    let unit = state.unit(stray).expect("the stray survives");
    assert_eq!(unit.order, aftermine_sim::Order::Idle);
    assert_eq!(reports, 2, "each sealed leg ends short once");
}

#[test]
fn a_pending_rank_past_every_slot_is_accepted_and_walks_to_the_last_one() {
    // Ranks and frames only choose among a click's slots, so a forged one
    // changes play, not coherence: every rank past the last slot shares it.
    let click = chassis::grid::TilePos::new(8, 3);
    for reverse in [false, true] {
        let resolve = |rank: u8| {
            let mut base = snapshot();
            base["units"][0]["order"] = json!({
                "order": "run",
                "goal": {"x": 8, "y": 3, "aim": {"pending": {"rank": rank, "reverse": reverse}}},
            });
            for key in ["path", "stall_ticks", "drive_speed"] {
                base["units"][0].as_object_mut().unwrap().remove(key);
            }
            let mut state: State = serde_json::from_value(base).expect("any rank is accepted");
            assert!(state.vision(PlayerId(0)).explored(click), "premise");
            let walker = state.units()[0].id;
            state.tick(&[]);
            state.validate_invariants().unwrap();
            let aftermine_sim::Order::Run { goal } = state.unit(walker).unwrap().order else {
                panic!("the walk stands");
            };
            assert!(
                !goal.is_pending(),
                "the explored click resolves on the first tick"
            );
            (state, walker, goal)
        };
        let (mut state, walker, goal) = resolve(u8::MAX);
        let (_, _, last) = resolve(168);
        let (_, _, first) = resolve(0);
        assert_eq!(goal, last, "rank 255 shares the last of the 169 slots");
        assert_ne!(goal.target(), first.target());
        for _ in 0..400 {
            if state.unit(walker).unwrap().order == aftermine_sim::Order::Idle {
                break;
            }
            state.tick(&[]);
            state.validate_invariants().unwrap();
        }
        assert_eq!(
            state.unit(walker).unwrap().order,
            aftermine_sim::Order::Idle
        );
        assert_eq!(state.unit(walker).unwrap().tile(), goal.destination());
    }
}

#[test]
fn a_dangling_order_target_is_not_a_forgery() {
    // The permissive reference rule, stated as a test: an order outliving
    // its victim by a tick is ordinary play, and refusing it would refuse
    // a state the sim produces every time something dies mid-chase.
    let mut base = snapshot();
    let live = u32::try_from(base["units"][0]["id"].as_u64().unwrap()).unwrap();
    let minted = u32::try_from(base["next_unit_id"].as_u64().unwrap()).unwrap();
    assert!(live < minted, "premise: the counter is ahead of the roster");
    base["units"][0]["order"] =
        json!({"order": "attack", "target": {"kind": "unit", "id": minted - 1}});
    let state: State =
        serde_json::from_value(base).expect("a minted-but-departed target is accepted");
    // And it stays a legal state as the brains discover the victim is gone.
    let mut state = state;
    run(&mut state, 5);
    state.validate_invariants().expect("still coherent");
    assert!(state.unit(UnitId(live)).is_some());
}

pub(crate) fn pending_crash(d: &Value) -> Value {
    let started = d["tick"].as_u64().unwrap() - 1;
    json!({
        "unit": 0, "player": 0, "kind": "condor", "heading": 0,
        "launch": d["units"][0]["pos"], "impact": d["units"][0]["pos"],
        "started": started, "arrival": started + aftermine_sim::stats::RULES.aircraft_crash_ticks,
    })
}

#[test]
fn pending_crash_geometry_identity_and_clock_are_validated() {
    let mut base = snapshot();
    base["aircraft_crashes"] = json!([pending_crash(&base)]);
    base["units"].as_array_mut().unwrap().remove(0);
    let state: State = serde_json::from_value(base.clone()).unwrap();
    let restored: State = serde_json::from_value(doc(&state)).unwrap();
    assert_eq!(state.hash(), restored.hash());
    let crash = &base["aircraft_crashes"][0];
    for (field, value) in [
        ("player", json!(255)),
        ("unit", json!(u32::MAX)),
        ("kind", json!("talon")),
        ("started", json!(u64::MAX)),
        ("arrival", json!(u64::MAX)),
        ("arrival", json!(0)),
        (
            "impact",
            json!(chassis::fx::Vec2Fx::new(
                chassis::fx::Fx::from_num(1000),
                chassis::fx::Fx::ZERO
            )),
        ),
        ("launch", json!({"x":{"bits": i64::MIN}, "y":{"bits":0}})),
    ] {
        let mut forged = base.clone();
        forged["aircraft_crashes"][0][field] = value;
        assert!(
            refusal(forged).contains("invalid pending aircraft crash"),
            "{field}"
        );
    }
    let mut duplicate = base.clone();
    duplicate["aircraft_crashes"] = json!([crash, crash]);
    assert!(refusal(duplicate).contains("invalid pending aircraft crash"));
    let mut terminal = base;
    terminal["result"] = json!({"outcome":"victory", "team":0});
    assert!(refusal(terminal).contains("invalid pending aircraft crash"));
}

#[test]
fn extreme_and_unphysical_aircraft_motion_is_rejected_without_arithmetic_overflow() {
    let mut base = snapshot();
    make_transport(&mut base);
    for (x, y) in [
        (i64::MIN, 0),
        (i64::MAX, 0),
        (0, i64::MIN),
        (
            chassis::fx::Fx::lit("0.13").to_bits(),
            chassis::fx::Fx::lit("0.13").to_bits(),
        ),
    ] {
        let mut forged = base.clone();
        forged["units"][0]["motor"]["motion"] = json!({"x":{"bits": x}, "y":{"bits":y}});
        assert!(refusal(forged).contains("invalid airborne motion"));
    }
}
