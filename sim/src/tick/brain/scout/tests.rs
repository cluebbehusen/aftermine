use crate::scenario::{PlayerSpec, ScenarioMode, UnitSpec};
use crate::stats::UnitKind;
use crate::{Command, Order, PlayerCommand, PlayerId, Scenario, State};
use chassis::grid::TilePos;

const NODE: TilePos = TilePos::new(16, 6);
const GOAL: TilePos = TilePos::new(32, 10);
const PLANNER: (i32, i32) = (3, 3);
const POCKET_END: (i32, i32) = (15, 10);

/// Ground west of a rock wall at column 16 whose only gap holds a scrap
/// node, a strip of ground east of the wall, and rock from column 19 on, so
/// no ground sees [`GOAL`]. A Harvester works the node from the strip, a
/// Surveyor stands where the west ground comes nearest the goal, and
/// another Surveyor stands at [`PLANNER`]. `victim_first` puts that
/// nearest one first in id order, the Harvester always second.
fn walled_pocket(victim_first: bool) -> State {
    let map = (0..13)
        .map(|y| {
            (0..40)
                .map(|x| match x {
                    0..=15 | 17 | 18 => '.',
                    16 if y == NODE.y => 's',
                    _ => '#',
                })
                .collect()
        })
        .collect();
    let surveyor = |(x, y)| UnitSpec {
        player: 0,
        kind: UnitKind::Surveyor,
        x,
        y,
    };
    let (first, last) = if victim_first {
        (POCKET_END, PLANNER)
    } else {
        (PLANNER, POCKET_END)
    };
    let scenario = Scenario {
        levels: Vec::new(),
        mode: ScenarioMode::Sandbox,
        name: "walled-pocket".into(),
        map,
        players: vec![PlayerSpec {
            name: "p0".into(),
            team: None,
            scrap: 0,
            bot: false,
            bot_config: None,
        }],
        units: vec![
            surveyor(first),
            UnitSpec {
                player: 0,
                kind: UnitKind::Harvester,
                x: NODE.x + 1,
                y: NODE.y,
            },
            surveyor(last),
        ],
        buildings: Vec::new(),
        meta: None,
    };
    let mut state = scenario.build().expect("fixture builds");
    while state.map.scrap_at(NODE) > 1 {
        state.map.extract_scrap(NODE);
    }
    let harvester = state.units[1].id;
    state.tick(&[command(Command::Harvest {
        units: vec![harvester],
        node: NODE,
        queue: false,
    })]);
    // Stop on the tick whose brain phase takes the node's last scrap.
    loop {
        let mut probe = state.clone();
        probe.tick(&[]);
        if probe.map.scrap_at(NODE) == 0 {
            return state;
        }
        state.tick(&[]);
    }
}

fn command(command: Command) -> PlayerCommand {
    PlayerCommand {
        player: PlayerId(0),
        command,
    }
}

fn surveyor_at(state: &State, (x, y): (i32, i32)) -> crate::UnitId {
    state
        .units
        .iter()
        .find(|unit| unit.kind == UnitKind::Surveyor && unit.tile() == TilePos::new(x, y))
        .expect("surveyor placed there")
        .id
}

#[test]
fn a_node_emptied_mid_phase_opens_the_ground_for_later_scouts() {
    // Units decide in id order on even ticks and in reverse on odd ones;
    // the planner must decide before the Harvester and the victim after.
    let mut state = walled_pocket(false);
    if state.current_tick() % 2 == 1 {
        state = walled_pocket(true);
    }
    let planner = surveyor_at(&state, PLANNER);
    let victim = surveyor_at(&state, POCKET_END);
    state.tick(&[
        command(Command::Scout {
            units: vec![planner],
            goal: GOAL,
            queue: false,
        }),
        command(Command::Scout {
            units: vec![victim],
            goal: GOAL,
            queue: false,
        }),
    ]);
    assert_eq!(state.map.scrap_at(NODE), 0, "premise: the node emptied");
    let victim = state.unit(victim).expect("alive");
    assert_eq!(victim.order, Order::Scout { tile: GOAL });
    assert_eq!(
        victim.path.as_ref().map(|path| path.goal),
        Some(TilePos::new(18, 10)),
        "the opened gap reaches ground nearer the goal"
    );
}
