use super::*;
use aftermine_sim::command::RejectReason;
use aftermine_sim::scenario::{BotStance, BuildingSpec, PlayerSpec, ScenarioMode, UnitSpec};
use aftermine_sim::{
    AttackTarget, BuildingId, Command, Event, Scenario, StallReason, UnitId, UnitKind,
};
use chassis::grid::TilePos;
use std::sync::Arc;

mod attack;
mod breach;
mod catalog;
mod clear;
mod composition;
mod crush;
mod defenses;
mod expansion;
mod gunship;
mod layout;
mod lift;
mod micro;
mod missions;
mod placement;
mod raid;
mod repair;
mod saving;
mod scouting;
mod settlement;
mod staging;
mod strike;
mod support;
mod teams;
mod warheads;
mod workers;

/// Fire from out of sight or a landed shell at `tile`, come from compass
/// point `from`.
pub(crate) fn fire_mark(tile: TilePos, from: u8) -> aftermine_sim::observation::FireMark {
    aftermine_sim::observation::FireMark {
        tile,
        from: chassis::compass::CompassPoint::try_from(from).expect("a compass point"),
    }
}

/// A 20 by 9 field with starts at (2, 1) and (17, 1), and a one-tile chasm
/// down column 8 when `chasm` holds.
pub(crate) fn strip(chasm: bool) -> Vec<String> {
    (0..9)
        .map(|row| {
            let mut tiles: Vec<char> = ".".repeat(20).chars().collect();
            if chasm {
                tiles[8] = '~';
            }
            if row == 1 {
                tiles[2] = '1';
                tiles[17] = '2';
            }
            tiles.into_iter().collect()
        })
        .collect()
}

/// A match on `map` between seats named `players`, none of them a bot, with
/// `units` as owner, kind and tile.
pub(crate) fn match_on(
    map: Vec<String>,
    players: &[&str],
    units: &[(u8, UnitKind, i32, i32)],
) -> Scenario {
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "staged".into(),
        map,
        players: players
            .iter()
            .map(|name| PlayerSpec {
                name: (*name).into(),
                team: None,
                scrap: 0,
                bot: false,
                bot_config: None,
            })
            .collect(),
        units: units
            .iter()
            .map(|&(player, kind, x, y)| UnitSpec { player, kind, x, y })
            .collect(),
        buildings: Vec::new(),
        meta: None,
    }
}

/// A half-turn-symmetric arena. Each seat's Harvesters stand equally far from
/// their two nearby scrap nodes, so the split depends on the tie-break.
pub(crate) const ARENA: [&str; 12] = [
    "########################",
    "#......................#",
    "#...............s......#",
    "#......s...............#",
    "#......................#",
    "#..1...............2...#",
    "#......................#",
    "#......................#",
    "#...............s......#",
    "#......s...............#",
    "#......................#",
    "########################",
];

/// The seat most stagings use: a Balanced Veteran, the rung that decides
/// every 12 ticks, which their timing assumes.
fn config() -> BotConfig {
    rung(BotDifficulty::Veteran)
}

/// A Balanced seat at `difficulty`.
fn rung(difficulty: BotDifficulty) -> BotConfig {
    BotConfig::new(difficulty, BotStance::Balanced, 11)
}

/// A seat that seldom builds static defense before it sees a threat, for
/// stagings about its economy.
fn thrifty() -> BotConfig {
    BotConfig::new(BotDifficulty::Veteran, BotStance::Aggressive, 38)
}

/// [`thrifty`] at Standard, for stagings of which answer a short defense
/// picks.
fn sizing_thrifty() -> BotConfig {
    BotConfig::new(BotDifficulty::Standard, BotStance::Aggressive, 38)
}

/// A seat that fortifies readily.
fn fortified() -> BotConfig {
    BotConfig::new(BotDifficulty::Standard, BotStance::Turtle, 35)
}

fn map(scenario: &Scenario) -> Arc<MapModel> {
    Arc::new(MapModel::from_scenario(scenario).unwrap())
}

/// A Balanced seat's defense stakes.
fn stakes() -> crate::defenses::Stakes {
    crate::defenses::Stakes {
        minimum: crate::missions::minimum(BotStance::Balanced),
    }
}

/// `me`'s fog-honest view with the whole map explored: every scrap node,
/// wreck, rock and Extractor frame known. Rival units and structures stay
/// as the seat sees them.
fn mapped(state: &State, me: PlayerId) -> ObservationData {
    let mut observation = ObservationData::fog_honest(state, me);
    observation.explored.fill(true);
    observation.known_scrap.clear();
    observation.known_wrecks.clear();
    observation.known_rock.clear();
    observation.known_frames.clear();
    for (pos, tile) in state.map().iter() {
        if tile.scrap > 0 {
            observation.known_scrap.push((pos, tile.scrap));
        }
        if tile.wreck > 0 {
            observation.known_wrecks.push((pos, tile.wreck));
        }
        if tile.terrain.blocks_ground() {
            observation.known_rock.push(pos);
        }
        if state.map().is_extractor_frame(pos) {
            observation.known_frames.push(pos);
        }
    }
    observation
}

/// The frame `observation`'s seat decides in on `map`.
fn home_frame(observation: &ObservationData, map: &MapModel) -> crate::frame::HomeFrame {
    crate::frame::HomeFrame::of(observation, map).unwrap()
}

fn seat(scenario: &Scenario, player: u8) -> Opponent {
    seat_with(scenario, player, config())
}

fn seat_with(scenario: &Scenario, player: u8, config: BotConfig) -> Opponent {
    Opponent::new(PlayerId(player), config, map(scenario))
}

/// `opponent` restored at `state` from its checkpoint, with `edit` applied to
/// the checkpoint's JSON first.
fn restored_with(
    opponent: &Opponent,
    scenario: &Scenario,
    state: &State,
    edit: impl FnOnce(&mut serde_json::Value),
) -> Opponent {
    let mut json = serde_json::to_value(opponent.checkpoint()).unwrap();
    edit(&mut json);
    let checkpoint: Checkpoint = serde_json::from_value(json).unwrap();
    Opponent::restore(&checkpoint, scenario, state, map(scenario)).unwrap()
}

/// Memory entries for enemy units, each as id, kind, tile and the tick it
/// was last seen.
fn remembered(units: impl IntoIterator<Item = (u32, UnitKind, TilePos, u64)>) -> serde_json::Value {
    units
        .into_iter()
        .map(|(id, kind, tile, seen)| {
            serde_json::json!({"id": id, "kind": kind, "tile": tile, "seen": seen})
        })
        .collect()
}

/// The census of a seat that remembers `units`, staged as [`remembered`]
/// gives them, as East's: every one but drones, by id.
pub(crate) fn counted(units: &serde_json::Value) -> serde_json::Value {
    let mut census: Vec<serde_json::Value> = units
        .as_array()
        .unwrap()
        .iter()
        .filter(|unit| {
            let kind: UnitKind = serde_json::from_value(unit["kind"].clone()).unwrap();
            !kind.stats().docks()
        })
        .map(|unit| serde_json::json!({"id": unit["id"], "kind": unit["kind"], "player": 1, "tile": unit["tile"], "seen": unit["seen"]}))
        .collect();
    census.sort_by_key(|unit| unit["id"].as_u64());
    census.into()
}

/// Every trait at the middle of its range.
pub(crate) fn middling() -> PersonalityTraits {
    PersonalityTraits {
        air: 50,
        siege: 50,
        support: 50,
        fortification: 50,
        greed: 50,
        guile: 50,
    }
}

/// A saturated seat's situation, not exposed and not severed, with middling
/// traits, nothing pulled, wanted or waited on, and Standard's margin,
/// economy and Deep Bore planning.
fn calm<'a>(
    observation: &'a ObservationData,
    map: &'a MapModel,
    memory: &'a crate::memory::Memory,
) -> crate::investments::Situation<'a> {
    crate::investments::Situation {
        observation,
        map,
        frame: home_frame(observation, map),
        memory,
        traits: middling(),
        saturation: 1_000,
        income: 400,
        depletion: 0,
        pull: Vec::new(),
        exposed: false,
        stakes: stakes(),
        severed: false,
        wanted: Vec::new(),
        units: Vec::new(),
        waiting: None,
        margin: crate::missions::margin(BotDifficulty::Standard),
        economy: crate::economy(BotDifficulty::Standard),
        plans_bores: crate::plans_deep_bores(BotDifficulty::Standard),
        lift_flak: 0,
        air_share: 0,
    }
}

pub(crate) fn arena(scrap: u32) -> Scenario {
    let seat = |name: &str| PlayerSpec {
        name: name.into(),
        team: None,
        scrap,
        bot: true,
        bot_config: Some(config()),
    };
    Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Match,
        name: "opponent arena".into(),
        map: ARENA.map(str::to_owned).to_vec(),
        players: vec![seat("west"), seat("east")],
        units: vec![
            harvester(0, 7, 6),
            harvester(0, 6, 6),
            harvester(1, 16, 5),
            harvester(1, 17, 5),
        ],
        buildings: Vec::new(),
        meta: None,
    }
}

/// The arena with a second west Foundry beside the first.
fn second_foundry(scrap: u32) -> Scenario {
    let mut scenario = arena(scrap);
    scenario.buildings.push(BuildingSpec {
        player: 0,
        kind: BuildingKind::Foundry,
        x: 3,
        y: 8,
    });
    scenario
}

/// Harvesters for `player` along its edge of the arena, enough to fill every
/// node it works there however full its stance and greed make it.
fn workforce(player: u8) -> Vec<UnitSpec> {
    (1..=10)
        .flat_map(|y| [1, 2].map(|x| (x, y)))
        .map(|(x, y)| {
            if player == 0 {
                harvester(0, x, y)
            } else {
                harvester(1, 23 - x, 11 - y)
            }
        })
        .collect()
}

/// Sentinels for `player` along its edge of the arena, worth the Balanced
/// stance's minimum army, so the seat is not exposed: it neither puts a
/// Turret before tech nor holds Harvesters back for its army.
fn standing_army(player: u8) -> Vec<UnitSpec> {
    (3..=9)
        .map(|x| {
            if player == 0 {
                unit(0, UnitKind::Sentinel, x, 10)
            } else {
                unit(1, UnitKind::Sentinel, 23 - x, 1)
            }
        })
        .collect()
}

fn harvester(player: u8, x: i32, y: i32) -> UnitSpec {
    UnitSpec {
        player,
        kind: UnitKind::Harvester,
        x,
        y,
    }
}

fn seat_units(state: &State, player: PlayerId) -> Vec<UnitId> {
    state
        .units()
        .iter()
        .filter(|unit| unit.player == player)
        .map(|unit| unit.id)
        .collect()
}

fn foundries(state: &State, player: PlayerId) -> Vec<BuildingId> {
    state
        .buildings()
        .iter()
        .filter(|building| building.player == player && building.kind == BuildingKind::Foundry)
        .map(|building| building.id)
        .collect()
}

fn building(player: u8, kind: BuildingKind, x: i32, y: i32) -> BuildingSpec {
    BuildingSpec { player, kind, x, y }
}

/// What `pick` takes from each of `commands` it accepts, in order.
fn commands_of<T>(commands: &[PlayerCommand], pick: impl FnMut(&Command) -> Option<T>) -> Vec<T> {
    commands
        .iter()
        .map(|command| &command.command)
        .filter_map(pick)
        .collect()
}

fn builds(commands: &[PlayerCommand]) -> Vec<(BuildingKind, TilePos)> {
    commands_of(commands, |command| match *command {
        Command::Build { kind, anchor, .. } => Some((kind, anchor)),
        _ => None,
    })
}

fn trains(commands: &[PlayerCommand]) -> Vec<(BuildingId, UnitKind)> {
    commands_of(commands, |command| match *command {
        Command::Train { building, kind } => Some((building, kind)),
        _ => None,
    })
}

fn harvests(commands: &[PlayerCommand]) -> Vec<(TilePos, Vec<UnitId>)> {
    commands_of(commands, |command| match command {
        Command::Harvest { units, node, .. } => Some((*node, units.clone())),
        _ => None,
    })
}

fn surrender(player: u8) -> PlayerCommand {
    PlayerCommand {
        player: PlayerId(player),
        command: Command::Surrender,
    }
}

fn unit(player: u8, kind: UnitKind, x: i32, y: i32) -> UnitSpec {
    UnitSpec { player, kind, x, y }
}

fn at(state: &State, x: i32, y: i32) -> UnitId {
    state
        .units()
        .iter()
        .find(|unit| unit.tile() == TilePos::new(x, y))
        .unwrap()
        .id
}

fn hunts(commands: &[PlayerCommand]) -> Vec<(Vec<UnitId>, TilePos)> {
    commands_of(commands, |command| match command {
        Command::Hunt { units, goal, .. } => Some((units.clone(), *goal)),
        _ => None,
    })
}

fn advances(commands: &[PlayerCommand]) -> Vec<(Vec<UnitId>, TilePos)> {
    commands_of(commands, |command| match command {
        Command::Advance { units, goal, .. } => Some((units.clone(), *goal)),
        _ => None,
    })
}

fn attacks(commands: &[PlayerCommand]) -> Vec<(Vec<UnitId>, AttackTarget)> {
    commands_of(commands, |command| match command {
        Command::Attack { units, target, .. } => Some((units.clone(), *target)),
        _ => None,
    })
}

fn run(player: u8, units: Vec<UnitId>, x: i32, y: i32) -> PlayerCommand {
    PlayerCommand {
        player: PlayerId(player),
        command: Command::Run {
            units,
            goal: TilePos::new(x, y),
            queue: false,
        },
    }
}
/// Restores `opponent` from its serialized checkpoint and plays both on for
/// `ticks`, the restored seat issuing the same commands and keeping the same
/// checkpoint every tick.
fn resumes_identically(
    opponent: &mut Opponent,
    scenario: &Scenario,
    state: &mut State,
    ticks: u64,
) {
    let json = serde_json::to_string(&opponent.checkpoint()).unwrap();
    let checkpoint: Checkpoint = serde_json::from_str(&json).unwrap();
    let mut restored = Opponent::restore(&checkpoint, scenario, state, map(scenario)).unwrap();
    let until = state.current_tick() + ticks;
    while state.current_tick() < until {
        let commands = opponent.act(state, &mut OwnEvents::default());
        assert_eq!(restored.act(state, &mut OwnEvents::default()), commands);
        assert_eq!(restored.checkpoint(), opponent.checkpoint());
        state.tick(&commands);
    }
}

/// Plays the west seat against scripted east commands until `until`,
/// returning every west trace.
fn play(
    opponent: &mut Opponent,
    state: &mut State,
    until: u64,
    script: &[(u64, PlayerCommand)],
) -> Vec<Trace> {
    let mut traces = Vec::new();
    let mut events = OwnEvents::default();
    while state.current_tick() < until {
        let now = state.current_tick();
        let (mut commands, trace) = opponent.act_traced(state, &mut events);
        traces.extend(trace);
        commands.extend(
            script
                .iter()
                .filter(|(tick, _)| *tick == now)
                .map(|(_, command)| command.clone()),
        );
        let ticked = state.tick(&commands);
        events.record(opponent.player(), state, &ticked.events);
    }
    traces
}

/// A half-turn-symmetric field wide enough that an army gathering near home
/// is out of sight of the enemy, with room for a raid to reach home without
/// crossing the attack's road.
const FIELD: [&str; 24] = [
    "################################################",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..1.......................................2...#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "#..............................................#",
    "################################################",
];

/// Sentinel spots beside the West Foundry on the field, nearer home than any
/// other staged unit: worth the Balanced stance's home reserve, so offense
/// leaves them there.
const GARRISON: [(i32, i32); 4] = [(2, 11), (2, 12), (2, 13), (4, 14)];

/// The field tile, on its southern rows clear of both starts and the
/// garrison, for the `index`th unit of a full staged mission list.
fn cap_spot(index: usize) -> (i32, i32) {
    (
        2 + i32::try_from(index % 32).unwrap(),
        17 + i32::try_from(index / 32).unwrap(),
    )
}

/// Adds West's garrison to the field.
fn garrison(scenario: &mut Scenario) {
    for (x, y) in GARRISON {
        scenario.units.push(unit(0, UnitKind::Sentinel, x, y));
    }
}

/// The field with both seats and no units.
pub(crate) fn field() -> Scenario {
    let mut scenario = arena(0);
    scenario.map = FIELD.map(str::to_owned).to_vec();
    scenario.units.clear();
    scenario
}

/// Scouting memory for West in `scenario` with East's start, its first
/// point, last seen at `seen` and every other point never.
fn scouted(scenario: &Scenario, seen: u64) -> serde_json::Value {
    let mut scouted = vec![0; crate::missions::points(&map(scenario), PlayerId(0)).len()];
    scouted[0] = seen;
    serde_json::json!(scouted)
}

fn runs(commands: &[PlayerCommand]) -> Vec<(Vec<UnitId>, TilePos)> {
    commands_of(commands, |command| match command {
        Command::Run { units, goal, .. } => Some((units.clone(), *goal)),
        _ => None,
    })
}

/// `scenario` built with West's Extractors refitted into Deep Bores.
fn bored(scenario: &Scenario) -> State {
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    for entry in value["buildings"].as_array_mut().unwrap() {
        if entry["player"] == 0 && entry["kind"] == "extractor" {
            entry["tier"] = 1.into();
        }
    }
    serde_json::from_value(value).unwrap()
}

/// `state` with `unit` at `hp`.
fn wounded(state: &State, unit: UnitId, hp: u32) -> State {
    let mut value = serde_json::to_value(state).unwrap();
    let units = value["units"].as_array_mut().unwrap();
    let entry = units
        .iter_mut()
        .find(|entry| entry["id"] == unit.0)
        .unwrap();
    entry["hp"] = hp.into();
    serde_json::from_value(value).unwrap()
}

/// `state` with `building` at `hp`.
fn damaged(state: &State, building: BuildingId, hp: u32) -> State {
    let mut value = serde_json::to_value(state).unwrap();
    let buildings = value["buildings"].as_array_mut().unwrap();
    let entry = buildings
        .iter_mut()
        .find(|entry| entry["id"] == building.0)
        .unwrap();
    entry["hp"] = hp.into();
    serde_json::from_value(value).unwrap()
}

/// The east seat's counterpart of west `commands` on a half-turn-symmetric
/// staging: units by their rank among the seat's units, buildings by rank
/// among its buildings of the same kind, and tiles rotated.
fn mirror(state: &State, commands: Vec<PlayerCommand>) -> Vec<PlayerCommand> {
    let sorted = |player: u8| {
        let mut units = seat_units(state, PlayerId(player));
        units.sort_unstable();
        units
    };
    let (west_units, east_units) = (sorted(0), sorted(1));
    let units = |units: Vec<UnitId>| {
        let mut units: Vec<UnitId> = units
            .into_iter()
            .map(|unit| east_units[west_units.iter().position(|id| *id == unit).unwrap()])
            .collect();
        units.sort_unstable();
        units
    };
    let (width, height) = (state.map().width(), state.map().height());
    let rotate = |tile: TilePos| TilePos::new(width - 1 - tile.x, height - 1 - tile.y);
    // A building's counterpart: the other seat's building of its kind at its
    // rank.
    let counterpart = |building: BuildingId| {
        let building = state.building(building).unwrap();
        let of = |player: u8| -> Vec<BuildingId> {
            state
                .buildings()
                .iter()
                .filter(|b| b.player == PlayerId(player) && b.kind == building.kind)
                .map(|b| b.id)
                .collect()
        };
        let seat = building.player.0;
        let index = of(seat).iter().position(|id| *id == building.id).unwrap();
        of(1 - seat)[index]
    };
    commands
        .into_iter()
        .map(|command| PlayerCommand {
            player: PlayerId(1),
            command: match command.command {
                Command::Harvest {
                    units: sent,
                    node,
                    queue,
                } => Command::Harvest {
                    units: units(sent),
                    node: rotate(node),
                    queue,
                },
                Command::Hunt {
                    units: sent,
                    goal,
                    queue,
                } => Command::Hunt {
                    units: units(sent),
                    goal: rotate(goal),
                    queue,
                },
                Command::Run {
                    units: sent,
                    goal,
                    queue,
                } => Command::Run {
                    units: units(sent),
                    goal: rotate(goal),
                    queue,
                },
                Command::Scout {
                    units: sent,
                    goal,
                    queue,
                } => Command::Scout {
                    units: units(sent),
                    goal: rotate(goal),
                    queue,
                },
                Command::Advance {
                    units: sent,
                    goal,
                    queue,
                } => Command::Advance {
                    units: units(sent),
                    goal: rotate(goal),
                    queue,
                },
                Command::Attack {
                    units: sent,
                    target: AttackTarget::Unit(enemy),
                    queue,
                } => Command::Attack {
                    units: units(sent),
                    target: AttackTarget::Unit(
                        west_units[east_units.iter().position(|id| *id == enemy).unwrap()],
                    ),
                    queue,
                },
                Command::Attack {
                    units: sent,
                    target: AttackTarget::Building(building),
                    queue,
                } => Command::Attack {
                    units: units(sent),
                    target: AttackTarget::Building(counterpart(building)),
                    queue,
                },
                Command::Load {
                    units: sent,
                    transport,
                    queue,
                } => Command::Load {
                    units: units(sent),
                    transport: units(vec![transport])[0],
                    queue,
                },
                Command::Unload {
                    transport,
                    at,
                    queue,
                } => Command::Unload {
                    transport: units(vec![transport])[0],
                    at: rotate(at),
                    queue,
                },
                Command::Build {
                    units: sent,
                    kind,
                    anchor,
                    queue,
                    defer,
                } => {
                    let (w, h) = kind.size();
                    Command::Build {
                        units: units(sent),
                        kind,
                        anchor: TilePos::new(width - w - anchor.x, height - h - anchor.y),
                        queue,
                        defer,
                    }
                }
                Command::RepairUnit {
                    units: sent,
                    target,
                    queue,
                } => Command::RepairUnit {
                    units: units(sent),
                    target: units(vec![target])[0],
                    queue,
                },
                Command::Train { building, kind } => Command::Train {
                    building: counterpart(building),
                    kind,
                },
                Command::Launch { building, target } => Command::Launch {
                    building: counterpart(building),
                    target: rotate(target),
                },
                Command::OrderRound { building } => Command::OrderRound {
                    building: counterpart(building),
                },
                other => panic!("this staging never issues {other:?}"),
            },
        })
        .collect()
}

fn advance_to(state: &mut State, tick: u64, commands: &[PlayerCommand]) {
    state.tick(commands);
    while state.current_tick() < tick {
        state.tick(&[]);
    }
}

#[test]
fn a_staged_foundry_spreads_its_harvesters_and_trains_its_army_first() {
    let scenario = arena(200);
    let mut state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    assert_eq!(opponent.player(), PlayerId(0));
    assert_eq!(opponent.profile, ResolvedProfile::resolve(config()));

    let (commands, trace) = opponent.act_traced(&state, &mut OwnEvents::default());
    let mut harvesters: Vec<UnitId> = state
        .units()
        .iter()
        .filter(|unit| unit.player == PlayerId(0) && unit.kind == UnitKind::Harvester)
        .map(|unit| unit.id)
        .collect();
    harvesters.sort_unstable();
    let foundry = foundries(&state, PlayerId(0))[0];
    let mut worked = harvests(&commands);
    worked.sort_unstable_by_key(|(node, _)| (node.y, node.x));
    assert_eq!(
        worked
            .iter()
            .map(|(node, units)| (*node, units.len()))
            .collect::<Vec<_>>(),
        [(TilePos::new(7, 3), 1), (TilePos::new(7, 9), 1)],
        "one Harvester on each nearby node"
    );
    let mut sent: Vec<UnitId> = worked.into_iter().flat_map(|(_, units)| units).collect();
    sent.sort_unstable();
    assert_eq!(sent, harvesters);
    assert_eq!(
        trains(&commands),
        [(foundry, UnitKind::Sentinel)],
        "with no army, Harvesters that would cost more than it wait for it"
    );
    let mut trace = trace.unwrap();
    let army = std::mem::take(&mut trace.army);
    assert_eq!(
        trace,
        Trace {
            tick: 0,
            player: PlayerId(0),
            bank: 200,
            events: Vec::new(),
            spent: UnitKind::Sentinel.stats().cost,
            purchases: vec![Purchase::Train {
                building: foundry,
                unit: UnitKind::Sentinel,
            }],
            unit_orders: 2,
            allowance: crate::decision::allowance(config().difficulty),
            target: None,
            protected: 0,
            missions: Vec::new(),
            members: Vec::new(),
            army: ArmyReasons::default(),
        }
    );
    assert_eq!(
        army.picks
            .iter()
            .map(|pick| (pick.building, pick.unit))
            .collect::<Vec<_>>(),
        [(foundry, UnitKind::Sentinel)],
        "the trace explains the purchase"
    );
    let report = state.tick(&commands);
    assert!(
        !report
            .events
            .iter()
            .any(|event| matches!(event, Event::CommandRejected { .. })),
        "{:?}",
        report.events
    );
    assert_eq!(
        opponent.act(&state, &mut OwnEvents::default()),
        Vec::new(),
        "off-cadence tick"
    );
}

#[test]
fn an_empty_bank_harvests_without_training() {
    let scenario = arena(0);
    let state = scenario.build().unwrap();
    let (commands, trace) = seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default());
    assert!(trains(&commands).is_empty());
    assert!(
        commands
            .iter()
            .all(|command| matches!(command.command, Command::Harvest { .. }))
    );
    let trace = trace.unwrap();
    assert_eq!((trace.bank, trace.spent), (0, 0));
    assert!(trace.purchases.is_empty());
}

#[test]
fn the_running_total_pays_for_one_unit_across_two_foundries() {
    let scenario = second_foundry(UnitKind::Harvester.stats().cost + 10);
    let state = scenario.build().unwrap();
    assert_eq!(foundries(&state, PlayerId(0)).len(), 2);
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert_eq!(
        trains(&commands),
        [(foundries(&state, PlayerId(0))[0], UnitKind::Harvester)]
    );
}

#[test]
fn ready_foundries_train_harvesters_while_their_nodes_want_more() {
    let mut scenario = second_foundry(1_000);
    scenario.units.extend(standing_army(0));
    let state = scenario.build().unwrap();
    let homes = foundries(&state, PlayerId(0));
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert_eq!(
        trains(&commands),
        [
            (homes[0], UnitKind::Harvester),
            (homes[1], UnitKind::Harvester)
        ]
    );
}

#[test]
fn saturated_harvesting_leaves_idle_foundries_to_production() {
    let mut scenario = second_foundry(1_000);
    scenario.units.extend(workforce(0));
    let state = scenario.build().unwrap();
    let homes = foundries(&state, PlayerId(0));
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert_eq!(
        trains(&commands),
        [
            (homes[0], UnitKind::Sentinel),
            (homes[1], UnitKind::Sentinel)
        ]
    );
}

#[test]
fn a_seat_without_harvesters_queues_one_behind_other_work() {
    let mut scenario = arena(300);
    scenario.units.retain(|unit| unit.player != 0);
    let mut state = scenario.build().unwrap();
    let foundry = foundries(&state, PlayerId(0))[0];
    let busy = PlayerCommand {
        player: PlayerId(0),
        command: Command::Train {
            building: foundry,
            kind: UnitKind::Sentinel,
        },
    };
    advance_to(&mut state, 12, &[busy]);
    let observation = ObservationData::fog_honest(&state, PlayerId(0));
    assert_eq!(observation.my_queues[0], [UnitKind::Sentinel], "premise");
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert_eq!(trains(&commands), [(foundry, UnitKind::Harvester)]);
}

#[test]
fn the_allowance_caps_unit_orders_but_not_purchases() {
    let scenario = spread_nodes(None);
    let state = scenario.build().unwrap();
    // Standard gives the fewest unit orders a decision.
    let narrow = rung(BotDifficulty::Standard);
    let (commands, trace) =
        seat_with(&scenario, 0, narrow).act_traced(&state, &mut OwnEvents::default());
    let trace = trace.unwrap();
    assert_eq!(
        u32::try_from(harvests(&commands).len()).unwrap(),
        trace.allowance,
        "{commands:?}"
    );
    assert_eq!(trains(&commands).len(), 1, "a purchase still happens");
    assert_eq!(trace.unit_orders, trace.allowance);
}

/// Adds a scrap node at each of `nodes` with one idle `player` Harvester
/// beside it, so the seat's next decision spends an order on each.
fn busy(scenario: &mut Scenario, player: u8, nodes: &[(i32, i32)]) {
    for (x, y) in nodes {
        let (column, row) = (usize::try_from(*x).unwrap(), usize::try_from(*y).unwrap());
        scenario.map[row].replace_range(column..=column, "s");
        scenario.units.push(harvester(player, *x, *y + 1));
    }
}

/// The field with scrap nodes spread around West's start, each far enough
/// from the next to be worked by an order of its own, sixteen idle West
/// Harvesters, and East's `raider` if any.
fn spread_nodes(raider: Option<(UnitKind, i32, i32)>) -> Scenario {
    let mut scenario = field();
    scenario.players[0].scrap = 1_000;
    for (x, y) in [
        (2, 3),
        (2, 19),
        (9, 3),
        (9, 19),
        (12, 8),
        (12, 14),
        (6, 1),
        (6, 21),
    ] {
        let (x, y) = (usize::try_from(x).unwrap(), usize::try_from(y).unwrap());
        scenario.map[y].replace_range(x..=x, "s");
    }
    scenario
        .units
        .extend((3..=10).flat_map(|x| [harvester(0, x, 9), harvester(0, x, 15)]));
    if let Some((kind, x, y)) = raider {
        scenario.units.push(unit(1, kind, x, y));
    }
    scenario
}

#[test]
fn each_rung_reacts_sooner_builds_more_and_orders_more_than_the_one_below() {
    let ticks_a_minute = 60 * u64::from(aftermine_sim::TICKS_PER_SECOND);
    let rungs = BotDifficulty::ALL.map(|difficulty| {
        (
            crate::decision_interval(difficulty),
            crate::economy(difficulty),
            u64::from(crate::decision::allowance(difficulty)) * ticks_a_minute
                / crate::decision_interval(difficulty),
        )
    });
    for pair in rungs.windows(2) {
        let [(slow, thin, few), (quick, full, many)] = pair else {
            unreachable!("pairs");
        };
        assert!(quick < slow && full > thin && many > few, "{rungs:?}");
    }
}

#[test]
fn decisions_follow_the_difficulty_interval_and_stop_after_the_result() {
    let scenario = arena(200);
    let mut state = scenario.build().unwrap();
    let mut standard = seat(&scenario, 0);
    let scrapheap = seat_with(&scenario, 0, rung(BotDifficulty::Scrapheap));
    let prime = seat_with(&scenario, 0, rung(BotDifficulty::Prime));
    let interval = crate::decision_interval;
    let (fast, mid, slow) = (
        interval(BotDifficulty::Prime),
        interval(BotDifficulty::Standard),
        interval(BotDifficulty::Scrapheap),
    );
    assert!(
        fast < mid && mid < slow,
        "premise: each rung decides at its own pace"
    );
    assert!(standard.decision_due(&state) && scrapheap.decision_due(&state));
    advance_to(&mut state, fast, &[]);
    assert!(prime.decision_due(&state));
    assert!(!standard.decision_due(&state));
    advance_to(&mut state, mid, &[]);
    assert!(standard.decision_due(&state));
    assert!(!scrapheap.decision_due(&state));
    advance_to(&mut state, slow, &[]);
    assert!(scrapheap.decision_due(&state));

    advance_to(&mut state, slow + mid, &[surrender(1)]);
    assert!(state.result().is_some());
    assert!(!standard.decision_due(&state));
    assert_eq!(
        standard.act_traced(&state, &mut OwnEvents::default()),
        (Vec::new(), None)
    );
}

#[test]
fn a_surrendered_or_foundry_less_seat_stays_silent() {
    let mut scenario = arena(200);
    scenario.mode = ScenarioMode::Sandbox;
    let mut state = scenario.build().unwrap();
    advance_to(&mut state, 12, &[surrender(0)]);
    assert!(state.result().is_none() && state.player(PlayerId(0)).resigned);
    let mut resigned = seat(&scenario, 0);
    assert!(resigned.decision_due(&state));
    assert_eq!(
        resigned.act_traced(&state, &mut OwnEvents::default()),
        (Vec::new(), None)
    );
    assert!(
        !seat(&scenario, 1)
            .act(&state, &mut OwnEvents::default())
            .is_empty()
    );

    // West's Foundry falls; its authored start stays.
    assert!(map(&scenario).start(PlayerId(0)).is_some(), "premise");
    let mut value = serde_json::to_value(scenario.build().unwrap()).unwrap();
    value["buildings"]
        .as_array_mut()
        .unwrap()
        .retain(|building| !(building["player"] == 0 && building["kind"] == "foundry"));
    let state: State = serde_json::from_value(value).unwrap();
    assert!(foundries(&state, PlayerId(0)).is_empty());
    assert_eq!(
        seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default()),
        (Vec::new(), None)
    );
}

#[test]
fn a_sandbox_seat_without_an_authored_start_stays_silent() {
    let mut scenario = arena(200);
    scenario.mode = ScenarioMode::Sandbox;
    let state = scenario.build().unwrap();
    assert!(
        !seat(&scenario, 0)
            .act(&state, &mut OwnEvents::default())
            .is_empty(),
        "premise: the seat decides from its start"
    );
    // The same Foundry, placed as a sandbox building instead.
    let start = map(&scenario).start(PlayerId(0)).unwrap();
    for row in &mut scenario.map {
        *row = row.replace('1', ".");
    }
    scenario
        .buildings
        .push(building(0, BuildingKind::Foundry, start.x, start.y));
    let state = scenario.build().unwrap();
    assert_eq!(foundries(&state, PlayerId(0)).len(), 1, "premise");
    assert_eq!(
        seat(&scenario, 0).act_traced(&state, &mut OwnEvents::default()),
        (Vec::new(), None)
    );
}

#[test]
fn a_decision_receives_only_its_seats_failures_since_the_last_one() {
    let mut scenario = arena(0);
    // The sealed goal's nearest reachable tile is the Harvester's own, so its
    // walk ends short on the tick it is ordered, inside the decision window.
    for (row, col, walls) in [
        (4, 9, "#"),
        (5, 8, "###"),
        (6, 8, "#.##"),
        (7, 8, "###"),
        (8, 9, "#"),
    ] {
        scenario.map[row].replace_range(col..col + walls.len(), walls);
    }
    let mut state = scenario.build().unwrap();
    let mut opponent = seat(&scenario, 0);
    let mut events = OwnEvents::default();
    let tick = |state: &mut State, events: &mut OwnEvents, commands: &[PlayerCommand]| {
        let ticked = state.tick(commands);
        events.record(PlayerId(0), state, &ticked.events);
    };
    let commands = opponent.act(&state, &mut events);
    tick(&mut state, &mut events, &commands);

    let harvester = seat_units(&state, PlayerId(0))[0];
    let train = |player: u8, building: BuildingId| PlayerCommand {
        player: PlayerId(player),
        command: Command::Train {
            building,
            kind: UnitKind::Harvester,
        },
    };
    let staged = [
        train(1, foundries(&state, PlayerId(1))[0]),
        train(0, foundries(&state, PlayerId(0))[0]),
        PlayerCommand {
            player: PlayerId(0),
            command: Command::Run {
                units: vec![harvester],
                goal: TilePos::new(9, 6),
                queue: false,
            },
        },
    ];
    tick(&mut state, &mut events, &staged);
    while state.current_tick() < 48 {
        if !opponent.decision_due(&state) {
            assert_eq!(opponent.act_traced(&state, &mut events), (Vec::new(), None));
        }
        tick(&mut state, &mut events, &[]);
    }

    let received = opponent.act_traced(&state, &mut events).1.unwrap().events;
    assert!(
        matches!(
            received.as_slice(),
            [
                OwnEvent::CommandRejected {
                    reason: RejectReason::NotEnoughScrap
                },
                OwnEvent::OrderStalled {
                    unit,
                    reason: StallReason::NoRoute,
                    ..
                },
            ] if *unit == harvester
        ),
        "{received:?}"
    );
    assert_eq!(events, OwnEvents::default());
}

#[test]
fn unexplored_scrap_is_never_targeted() {
    let mut scenario = arena(0);
    for y in [3, 9] {
        scenario.map[y].replace_range(7..8, ".");
    }
    let state = scenario.build().unwrap();
    let fogged = ObservationData::fog_honest(&state, PlayerId(0));
    let nodes: Vec<TilePos> = state
        .map()
        .iter()
        .filter(|(_, tile)| tile.scrap > 0)
        .map(|(node, _)| node)
        .collect();
    assert!(fogged.known_scrap.is_empty());
    assert_eq!(nodes.len(), 2, "premise: distant scrap exists");
    assert!(nodes.iter().all(|node| !fogged.explored(*node)));
    assert!(
        seat(&scenario, 0)
            .act(&state, &mut OwnEvents::default())
            .iter()
            .all(|command| !matches!(command.command, Command::Harvest { .. }))
    );
}

#[test]
fn mirrored_seats_issue_mirrored_commands() {
    let scenario = arena(200);
    let state = scenario.build().unwrap();
    let west = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let east = seat(&scenario, 1).act(&state, &mut OwnEvents::default());
    assert!(!west.is_empty());
    assert_eq!(mirror(&state, west), east);
}

#[test]
fn identical_runs_and_a_mid_game_clone_repeat_commands_and_hash() {
    let mut scenario = Scenario::skirmish();
    for seat in &mut scenario.players {
        seat.bot = true;
        seat.bot_config = Some(config());
    }
    let run = |ticks: u64| {
        let mut state = scenario.build().unwrap();
        let mut seats = [seat(&scenario, 0), seat(&scenario, 1)];
        let mut history = Vec::new();
        for _ in 0..ticks {
            let commands: Vec<_> = seats
                .iter_mut()
                .flat_map(|seat| seat.act(&state, &mut OwnEvents::default()))
                .collect();
            history.extend(commands.iter().cloned());
            state.tick(&commands);
        }
        (state, seats, history)
    };

    let (first, _, first_history) = run(600);
    let (second, _, second_history) = run(600);
    assert_eq!(first.hash(), second.hash());
    assert_eq!(first_history, second_history);
    assert!(
        first_history
            .iter()
            .any(|command| matches!(command.command, Command::Train { .. }))
    );

    let (mut state, mut seats, _) = run(300);
    let mut clone_state = state.clone();
    let mut clone_seats = seats.clone();
    for _ in 0..300 {
        let commands: Vec<_> = seats
            .iter_mut()
            .flat_map(|seat| seat.act(&state, &mut OwnEvents::default()))
            .collect();
        let cloned: Vec<_> = clone_seats
            .iter_mut()
            .flat_map(|seat| seat.act(&clone_state, &mut OwnEvents::default()))
            .collect();
        assert_eq!(commands, cloned);
        state.tick(&commands);
        clone_state.tick(&cloned);
    }
    assert_eq!(state.hash(), clone_state.hash());
    assert_eq!(state.hash(), first.hash());
}

#[test]
fn checkpoints_round_trip_and_restore_only_opponent_seats() {
    let scenario = arena(200);
    let state = scenario.build().unwrap();
    let opponent = seat(&scenario, 1);
    let checkpoint = opponent.checkpoint();
    let json = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(json["player"], 1);
    let decoded: Checkpoint = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(decoded, checkpoint);
    let mut restored = Opponent::restore(&decoded, &scenario, &state, map(&scenario)).unwrap();
    assert_eq!(restored.player(), opponent.player());
    assert_eq!(restored.profile, opponent.profile);
    assert_eq!(
        restored.act(&state, &mut OwnEvents::default()),
        opponent.clone().act(&state, &mut OwnEvents::default())
    );
    let mut unknown = json;
    unknown["plans"] = serde_json::json!([]);
    assert!(serde_json::from_value::<Checkpoint>(unknown).is_err());

    let model = map(&scenario);
    let rejected = |scenario: &Scenario, player: u8| {
        Opponent::restore(
            &Checkpoint {
                player: PlayerId(player),
                ..checkpoint.clone()
            },
            scenario,
            &state,
            Arc::clone(&model),
        )
        .err()
        .unwrap()
    };
    assert_eq!(rejected(&scenario, 2), "invalid controller seat");
    let mut extra = scenario.clone();
    extra.players.push(extra.players[1].clone());
    assert_eq!(
        rejected(&extra, 2),
        "invalid controller seat",
        "the world must hold the seat too"
    );
    let mut human = scenario.clone();
    human.players[1].bot = false;
    assert_eq!(
        rejected(&human, 1),
        "checkpoint seat is not a configured bot"
    );
    let mut empty = scenario.clone();
    empty.players[1].bot_config = None;
    assert_eq!(
        rejected(&empty, 1),
        "checkpoint seat is not a configured bot"
    );
}

#[test]
fn a_producer_about_to_finish_queues_its_next_unit_now() {
    let mut scenario = second_foundry(1_000);
    scenario.units.extend(workforce(0));
    let mut state = scenario.build().unwrap();
    let homes = foundries(&state, PlayerId(0));
    let busy: Vec<PlayerCommand> = homes
        .iter()
        .map(|building| PlayerCommand {
            player: PlayerId(0),
            command: Command::Train {
                building: *building,
                kind: UnitKind::Sentinel,
            },
        })
        .collect();
    let finishes = u64::from(UnitKind::Sentinel.stats().train_ticks);
    // The last decision before the Sentinels finish, and the one before it.
    let last = (finishes - 1) / 12 * 12;
    advance_to(&mut state, last - 12, &busy);
    let early = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert!(trains(&early).is_empty(), "{early:?}");
    advance_to(&mut state, last, &[]);
    let late = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert_eq!(
        trains(&late),
        [
            (homes[0], UnitKind::Sentinel),
            (homes[1], UnitKind::Sentinel)
        ],
        "each queues its next unit before it would stand empty"
    );
}

#[test]
fn harvesters_that_outprice_the_army_take_only_what_it_leaves() {
    // Scrap for a Harvester but not a Sentinel: the Foundry the army could
    // not use still trains a Harvester.
    let scenario = arena(60);
    let state = scenario.build().unwrap();
    let foundry = foundries(&state, PlayerId(0))[0];
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    assert_eq!(trains(&commands), [(foundry, UnitKind::Harvester)]);
}

#[test]
fn workers_bought_before_production_never_cost_more_than_the_army() {
    // Two Sentinels against two Harvesters leave the price of one more
    // Harvester before production, not one at each Foundry; production then
    // spends the rest.
    let mut scenario = second_foundry(140);
    scenario.units.push(unit(0, UnitKind::Sentinel, 9, 9));
    scenario.units.push(unit(0, UnitKind::Sentinel, 9, 10));
    let state = scenario.build().unwrap();
    let commands = seat(&scenario, 0).act(&state, &mut OwnEvents::default());
    let workers = trains(&commands)
        .into_iter()
        .filter(|(_, kind)| *kind == UnitKind::Harvester)
        .count();
    assert_eq!(workers, 1, "{commands:?}");
}

#[test]
fn a_seat_without_an_army_puts_up_a_turret_before_tech() {
    let target = |scenario: &Scenario| {
        let state = scenario.build().unwrap();
        seat_with(scenario, 0, thrifty())
            .act_traced(&state, &mut OwnEvents::default())
            .1
            .unwrap()
            .target
            .map(|target| target.investment)
    };
    let mut exposed = arena(0);
    exposed.units.extend(workforce(0));
    assert!(
        matches!(
            target(&exposed),
            Some(Investment::Defense {
                kind: BuildingKind::Turret,
                ..
            })
        ),
        "{:?}",
        target(&exposed)
    );
    let mut armed = exposed.clone();
    armed.units.extend(standing_army(0));
    assert!(
        matches!(target(&armed), Some(Investment::Tech(_))),
        "an army to speak of saves for tech: {:?}",
        target(&armed)
    );
}
