//! The `driver live` vocabulary: every debug-socket subcommand, its
//! translation into protocol requests (parsed fully before any socket
//! is touched), and the capture-sequence contact-sheet helper.

use crate::parse::{
    building_kind_help, parse_building_kind, parse_key, parse_mouse_button, parse_point,
    parse_tile, parse_unit_kind, parse_wire_name, unit_kind_help,
};
use aftermine_driver::client::Client;
use aftermine_protocol::{FogView, Key, RawEvent, Request, RequestEnvelope, StateFilter};
use aftermine_sim::{
    AttackTarget, BuildingId, Command, PlayerId, RememberedBuilding, Target, UnitId,
};
use anyhow::{Context, Result, bail};
use chassis::grid::TilePos;
use clap::{Args, Subcommand};

/// The one finger injected touch gestures use; each gesture lifts it
/// before the next begins.
const INJECTED_FINGER: u64 = 1;

#[derive(Subcommand)]
pub(crate) enum LiveCmd {
    /// Tick, pause state, scenario, versions.
    Status,
    /// Structured sim snapshot.
    State {
        /// Include the ASCII map.
        #[arg(long)]
        map: bool,
    },
    /// The world as one seat knows it under fog: visibility mask, entities
    /// under current sight, ghost memories, remembered salvage, contacts.
    Fog {
        /// The seat whose knowledge to report.
        player: u8,
    },
    /// The seat's fog view as compact text: bank, own units and
    /// structures, what it sees and remembers of other seats, and with
    /// `--map`, a map of it all.
    Digest {
        /// The seat whose knowledge to report.
        player: u8,
        /// Draw the map too, with terrain from this scenario file (the map
        /// every seat knows before the match).
        #[arg(long, value_name = "SCENARIO")]
        map: Option<std::path::PathBuf>,
    },
    /// Camera pose and visible world rect.
    Camera,
    /// Shell mode and active menu state.
    Ui,
    /// Native GPU-shell frame timing collected under --profile-frames.
    Performance {
        /// Clear the completed timing window after taking the snapshot.
        #[arg(long)]
        reset: bool,
    },
    /// Canonical state fingerprint.
    Hash,
    /// Fast-forward N ticks; works while paused.
    Advance {
        /// Tick count.
        ticks: u64,
    },
    /// Advance a small number of ticks while preserving transient
    /// presentation and returning the sim events.
    Step {
        /// Tick count (capped at 120 by the protocol).
        ticks: u64,
    },
    /// Stop the wall clock (rendering continues).
    Pause,
    /// Restart the wall clock.
    Resume,
    /// Wall-clock speed multiplier.
    Speed {
        /// e.g. 4.0 for fast-forward, 0.25 for slow motion.
        multiplier: f64,
    },
    /// Send any sim command as JSON, for orders with no verb of their own.
    /// Its `type` names the command in snake case; an unknown type lists
    /// every command, and a missing field is named in the error.
    Send {
        /// Acting player index.
        player: u8,
        /// Command JSON, e.g. `{"type":"stop","units":[3]}`.
        json: String,
    },
    /// Hunt units to a tile, stopping to fight every enemy unit and
    /// structure met on the way.
    Hunt {
        #[command(flatten)]
        squad: Squad,
        /// Goal as "x,y".
        #[arg(long)]
        to: String,
    },
    /// Resume a session from a replay file (fast-forwards, keeps recording).
    LoadReplay {
        /// Replay JSON path.
        path: String,
    },
    /// Run units to a tile without engaging enemies.
    Run {
        #[command(flatten)]
        squad: Squad,
        /// Goal as "x,y".
        #[arg(long)]
        to: String,
    },
    /// Advance units to a tile, firing in-range primary weapons without
    /// stopping or chasing.
    AdvanceUnits {
        #[command(flatten)]
        squad: Squad,
        /// Goal as "x,y".
        #[arg(long)]
        to: String,
    },
    /// Walk units on a looping circuit, engaging everything met.
    Patrol {
        /// Acting player index.
        player: u8,
        /// Unit ids, comma-separated.
        #[arg(long, value_delimiter = ',')]
        units: Vec<u32>,
        /// Waypoint as "x,y"; repeat for each stop on the circuit.
        #[arg(long = "via")]
        via: Vec<String>,
    },
    /// Attack an enemy unit.
    AttackUnit {
        #[command(flatten)]
        squad: Squad,
        /// Victim unit id.
        #[arg(long)]
        target: u32,
    },
    /// Attack an enemy building, by id while it is in sight, or by its
    /// anchor with --at, which also reaches one remembered out of sight:
    /// remembered structures carry no id.
    AttackBuilding {
        #[command(flatten)]
        squad: Squad,
        /// Victim building id.
        #[arg(long, required_unless_present = "at", conflicts_with = "at")]
        target: Option<u32>,
        /// The victim's anchor as "x,y", as the digest lists it.
        #[arg(long)]
        at: Option<String>,
    },
    /// Put harvesters on a scrap node: a scrap tile, or a wreck's tile to
    /// collect the wreck.
    Harvest {
        #[command(flatten)]
        squad: Squad,
        /// Node tile as "x,y".
        #[arg(long)]
        node: String,
    },
    /// Queue a unit at an own structure that trains it.
    Train {
        /// Acting player index.
        player: u8,
        /// Producing building id.
        #[arg(long)]
        building: u32,
        #[arg(long, value_parser = parse_unit_kind, help = unit_kind_help())]
        kind: aftermine_sim::UnitKind,
        /// How many to queue, 1 to 5. A paced playtest counts them as one
        /// order.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=5))]
        count: u8,
    },
    /// Start a construction site with harvesters, paid now. Repeating it
    /// with an unfinished site's kind and anchor adds builders to that site.
    Build {
        #[command(flatten)]
        squad: Squad,
        #[arg(long, value_parser = parse_building_kind, help = building_kind_help())]
        kind: aftermine_sim::BuildingKind,
        /// Anchor tile as "x,y" (top-left of the footprint).
        #[arg(long)]
        at: String,
        /// Build on explored ground out of sight, the shell's
        /// explored-but-unseen mode: paid now, the site claims its ground
        /// once its whole footprint is in sight, and a blocker found then
        /// refunds it in full.
        #[arg(long)]
        defer: bool,
    },
    /// Send harvesters to weld a damaged own finished building. To add
    /// builders to an unfinished site, repeat `build` with its kind and
    /// anchor.
    Repair {
        #[command(flatten)]
        squad: Squad,
        /// The building to weld.
        #[arg(long)]
        building: u32,
    },
    /// Send harvesters to weld a wounded own ground unit (billed per
    /// hp against the patient's cost; air patients refuse).
    RepairUnit {
        #[command(flatten)]
        squad: Squad,
        /// The wounded machine.
        #[arg(long)]
        target: u32,
    },
    /// Send units to escort an own unit: hold a slot around it, fight
    /// threats near it, and weld its group whenever it stops.
    Accompany {
        #[command(flatten)]
        squad: Squad,
        /// The escorted unit.
        #[arg(long)]
        target: u32,
    },
    /// Send harvesters to strip an own built building for a partial
    /// refund (Foundries refuse; sites keep Cancel).
    Salvage {
        #[command(flatten)]
        squad: Squad,
        /// The building coming down.
        #[arg(long)]
        building: u32,
    },
    /// Lift an own finished building one rung up its upgrade ladder,
    /// paid now; it is offline until the upgrade finishes.
    Upgrade {
        /// Acting player index.
        player: u8,
        /// The building to upgrade.
        #[arg(long)]
        building: u32,
    },
    /// Scrap an own unfinished site: full refund before work, health-scaled afterward.
    /// On an upgrading building, cancel the upgrade for its full price instead.
    Cancel {
        /// Acting player index.
        player: u8,
        /// The site's or upgrading building's id.
        #[arg(long)]
        building: u32,
    },
    /// Set (or clear) a building's rally point.
    Rally {
        /// Acting player index.
        player: u8,
        /// The building id.
        #[arg(long)]
        building: u32,
        /// Rally tile as "x,y" (omit with --clear).
        #[arg(long, conflicts_with_all = ["clear", "unit"])]
        tile: Option<String>,
        /// An own unit for new units to escort.
        #[arg(long, conflicts_with = "clear")]
        unit: Option<u32>,
        /// Clear the rally instead.
        #[arg(long)]
        clear: bool,
    },
    /// Halt units.
    Stop {
        /// Acting player index.
        player: u8,
        /// Unit ids, comma-separated.
        #[arg(long, value_delimiter = ',')]
        units: Vec<u32>,
    },
    /// Inject a scroll-wheel event into the input funnel.
    InjectWheel {
        /// Notches; positive zooms in.
        delta: f32,
    },
    /// Inject a key press (and release).
    InjectKey {
        /// A mapped key: letters, arrows, tab, enter, escape, space,
        /// backspace, pageup/pagedown/home/end, f1/f5-f8, shift, ctrl, or 1-9.
        key: String,
    },
    /// Inject a key press WITHOUT the release — held-key states (panning,
    /// modifiers) stay held until inject-key-up.
    InjectKeyDown {
        /// A mapped key, as inject-key accepts.
        key: String,
    },
    /// Inject a key release without a press.
    InjectKeyUp {
        /// A mapped key, as inject-key accepts.
        key: String,
    },
    /// Inject a chord: every key pressed in order, then released in
    /// reverse, so `ctrl+1` assigns a control group.
    InjectChord {
        /// Keys joined with '+', e.g. "ctrl+1" or "shift+f1".
        keys: String,
    },
    /// Inject typed text, one Text event per character — drives the
    /// save-name field the way a keyboard's char stream does.
    InjectText {
        /// Printable ASCII; anything else is refused.
        text: String,
    },
    /// Inject a cursor move.
    InjectMouseMove {
        /// Window x.
        x: f32,
        /// Window y.
        y: f32,
    },
    /// Inject a mouse-button press without releasing it.
    InjectMouseDown {
        /// "left", "right", or "middle".
        button: String,
        /// Window x.
        x: f32,
        /// Window y.
        y: f32,
    },
    /// Inject a mouse-button release without pressing it.
    InjectMouseUp {
        /// "left", "right", or "middle".
        button: String,
        /// Window x.
        x: f32,
        /// Window y.
        y: f32,
    },
    /// Inject a full click (down + up) at a window position.
    InjectClick {
        /// "left", "right", or "middle".
        button: String,
        /// Window x.
        x: f32,
        /// Window y.
        y: f32,
    },
    /// Drag between two window positions over several rendered frames.
    InjectDrag {
        /// Start as "x,y" window coordinates.
        #[arg(long)]
        from: String,
        /// End as "x,y" window coordinates.
        #[arg(long)]
        to: String,
        /// Mouse-move events between press and release (1-120).
        #[arg(long, default_value_t = 6)]
        steps: u32,
        /// "left", "right", or "middle".
        #[arg(long, default_value = "left")]
        button: String,
    },
    /// Inject a fingertip tap (touch down + up) at a window position.
    InjectTap {
        /// Window x.
        x: f32,
        /// Window y.
        y: f32,
    },
    /// Drag one finger between two window positions over several frames.
    InjectTouchDrag {
        /// Start as "x,y" window coordinates.
        #[arg(long)]
        from: String,
        /// End as "x,y" window coordinates.
        #[arg(long)]
        to: String,
        /// Touch-move events between touch down and up (1-120).
        #[arg(long, default_value_t = 6)]
        steps: u32,
    },
    /// Inject a controller button press and release.
    InjectPad {
        /// A button by position: south, east, west, north, dpad-up,
        /// dpad-down, dpad-left, dpad-right, left-shoulder, right-shoulder,
        /// left-trigger, right-trigger, left-stick, right-stick, select,
        /// start, or play-pause.
        button: String,
        /// The pad's id.
        #[arg(long, default_value_t = 0)]
        pad: u64,
    },
    /// Inject a controller button press without the release.
    InjectPadDown {
        /// A button, as inject-pad accepts.
        button: String,
        /// The pad's id.
        #[arg(long, default_value_t = 0)]
        pad: u64,
    },
    /// Inject a controller button release without the press.
    InjectPadUp {
        /// A button, as inject-pad accepts.
        button: String,
        /// The pad's id.
        #[arg(long, default_value_t = 0)]
        pad: u64,
    },
    /// Inject a stick position; 0 0 centers it.
    InjectPadStick {
        /// "left" or "right".
        stick: String,
        /// Rightward deflection, -1 to 1.
        #[arg(allow_negative_numbers = true)]
        x: f32,
        /// Downward deflection, -1 to 1.
        #[arg(allow_negative_numbers = true)]
        y: f32,
        /// The pad's id.
        #[arg(long, default_value_t = 0)]
        pad: u64,
    },
    /// Inject a finger's travel across a remote's touch surface, which spans
    /// 2 across.
    InjectPadSwipe {
        /// Rightward travel.
        #[arg(allow_negative_numbers = true)]
        x: f32,
        /// Downward travel.
        #[arg(allow_negative_numbers = true)]
        y: f32,
        /// The pad's id.
        #[arg(long, default_value_t = 0)]
        pad: u64,
    },
    /// Inject a controller connecting.
    InjectPadConnect {
        /// Whose layout names its buttons: xbox, playstation, switch,
        /// steamdeck, remote, or other.
        #[arg(long, default_value = "xbox")]
        family: String,
        /// The pad's id.
        #[arg(long, default_value_t = 0)]
        pad: u64,
    },
    /// Inject a controller disconnecting.
    InjectPadDisconnect {
        /// The pad's id.
        #[arg(long, default_value_t = 0)]
        pad: u64,
    },
    /// Capture the current frame to a PNG.
    Screenshot {
        /// Output path (shell-relative unless absolute).
        #[arg(short, long)]
        out: Option<String>,
    },
    /// Capture a frame sequence with sim ticks between frames, plus a
    /// downscaled contact sheet for reading motion at a glance.
    CaptureSequence {
        /// Frames to capture (2-64).
        #[arg(long, default_value_t = 8)]
        frames: u32,
        /// Sim ticks advanced between frames.
        #[arg(long, default_value_t = 5)]
        ticks_between: u64,
        /// Preserve transient effects between frames instead of using
        /// presentation-suppressing bulk advances.
        #[arg(long)]
        present: bool,
        /// Output directory for frame-NNN.png and sheet.png.
        #[arg(short, long)]
        out: std::path::PathBuf,
    },
    /// Toggle the debug overlay.
    Overlay,
    /// Swap in another scenario file.
    Load {
        /// Scenario JSON path.
        path: String,
    },
    /// Save the session replay.
    SaveReplay {
        /// Output path.
        path: String,
    },
}

fn units(ids: Vec<u32>) -> Vec<UnitId> {
    ids.into_iter().map(UnitId).collect()
}

/// Who acts, with which units, and whether the order waits its turn.
#[derive(Args)]
pub(crate) struct Squad {
    /// Acting player index.
    player: u8,
    /// Unit ids, comma-separated.
    #[arg(long, value_delimiter = ',')]
    units: Vec<u32>,
    /// Append behind current orders instead of replacing them.
    #[arg(long)]
    queue: bool,
}

impl Squad {
    /// The acting player.
    pub(crate) fn player(&self) -> PlayerId {
        PlayerId(self.player)
    }

    /// The order `command` builds from these units and the queue flag.
    fn send(self, command: impl FnOnce(Vec<UnitId>, bool) -> Command) -> Request {
        Request::SendCommand {
            player: PlayerId(self.player),
            command: command(units(self.units), self.queue),
        }
    }
}

/// The attack by `squad` on the structure its player knows anchored at
/// `at`, as `view` shows it: by id while in sight, else as remembered.
pub(crate) fn attack_at(squad: Squad, at: &str, view: &FogView) -> Result<Request> {
    let anchor = parse_tile(at)?;
    let anchored = |tile: [i32; 2]| TilePos::new(tile[0], tile[1]) == anchor;
    let target: AttackTarget = if let Some(building) = view
        .buildings
        .iter()
        .find(|building| building.player != view.player && anchored(building.anchor))
    {
        Target::Building(BuildingId(building.id)).into()
    } else if let Some((owner, building_kind)) = view
        .ghosts
        .iter()
        .find(|ghost| anchored(ghost.anchor))
        .map(|ghost| (ghost.owner, ghost.kind))
        .or_else(|| {
            view.public_buildings
                .iter()
                .find(|public| anchored(public.anchor))
                .map(|public| (public.owner, public.kind))
        })
    {
        AttackTarget::RememberedBuilding(RememberedBuilding {
            owner: PlayerId(owner),
            building_kind,
            anchor,
        })
    } else {
        bail!(
            "no other seat's structure is known anchored at ({},{})",
            anchor.x,
            anchor.y
        )
    };
    Ok(squad.send(|units, queue| Command::Attack {
        units,
        target,
        queue,
    }))
}

#[expect(clippy::too_many_lines, reason = "one arm per live subcommand")]
pub(crate) fn live_requests(cmd: LiveCmd) -> Result<Vec<Request>> {
    Ok(vec![match cmd {
        LiveCmd::Status => Request::Status,
        LiveCmd::State { map } => Request::QueryState {
            filter: StateFilter {
                map,
                ..StateFilter::default()
            },
        },
        LiveCmd::Fog { player } => Request::QueryFogView {
            player: PlayerId(player),
        },
        LiveCmd::Camera => Request::QueryCamera,
        LiveCmd::Ui => Request::QueryUi,
        LiveCmd::Performance { reset } => Request::QueryPerformance { reset },
        LiveCmd::Hash => Request::StateHash,
        LiveCmd::Advance { ticks } => Request::AdvanceTicks { ticks },
        LiveCmd::Step { ticks } => Request::PresentTicks { ticks },
        LiveCmd::Pause => Request::Pause,
        LiveCmd::Resume => Request::Resume,
        LiveCmd::Speed { multiplier } => Request::SetSpeed { multiplier },
        LiveCmd::Send { player, json } => {
            let command =
                serde_json::from_str::<serde_json::Value>(&json).context("parsing command JSON")?;
            let envelope = serde_json::json!({
                "id": 0,
                "method": "send_command",
                "params": {
                    "player": player,
                    "command": command,
                },
            });
            serde_json::from_value::<RequestEnvelope>(envelope)
                .context("parsing command JSON")?
                .request
        }
        LiveCmd::Run { squad, to } => {
            let goal = parse_tile(&to)?;
            squad.send(|units, queue| Command::Run { units, goal, queue })
        }
        LiveCmd::AdvanceUnits { squad, to } => {
            let goal = parse_tile(&to)?;
            squad.send(|units, queue| Command::Advance { units, goal, queue })
        }
        LiveCmd::Patrol {
            player,
            units: ids,
            via,
        } => Request::SendCommand {
            player: PlayerId(player),
            command: Command::Patrol {
                units: units(ids),
                waypoints: via
                    .iter()
                    .map(|w| parse_tile(w))
                    .collect::<Result<Vec<_>>>()?,
            },
        },
        LiveCmd::Hunt { squad, to } => {
            let goal = parse_tile(&to)?;
            squad.send(|units, queue| Command::Hunt { units, goal, queue })
        }
        LiveCmd::LoadReplay { path } => Request::LoadReplay { path },
        LiveCmd::AttackUnit { squad, target } => squad.send(|units, queue| Command::Attack {
            units,
            target: Target::Unit(UnitId(target)).into(),
            queue,
        }),
        LiveCmd::AttackBuilding {
            squad,
            target: Some(target),
            ..
        } => squad.send(|units, queue| Command::Attack {
            units,
            target: Target::Building(BuildingId(target)).into(),
            queue,
        }),
        LiveCmd::AttackBuilding { .. } => {
            bail!("attack-building --at reads the seat's view, so it is executed directly")
        }
        LiveCmd::Harvest { squad, node } => {
            let node = parse_tile(&node)?;
            squad.send(|units, queue| Command::Harvest { units, node, queue })
        }
        LiveCmd::Train {
            player,
            building,
            kind,
            count,
        } => {
            let train = Request::SendCommand {
                player: PlayerId(player),
                command: Command::Train {
                    building: BuildingId(building),
                    kind,
                },
            };
            return Ok(vec![train; usize::from(count)]);
        }
        LiveCmd::Stop { player, units: ids } => Request::SendCommand {
            player: PlayerId(player),
            command: Command::Stop { units: units(ids) },
        },
        LiveCmd::Build {
            squad,
            kind,
            at,
            defer,
        } => {
            let anchor = parse_tile(&at)?;
            squad.send(|units, queue| Command::Build {
                units,
                kind,
                anchor,
                queue,
                defer,
            })
        }
        LiveCmd::Repair { squad, building } => squad.send(|units, queue| Command::Repair {
            units,
            building: BuildingId(building),
            queue,
        }),
        LiveCmd::RepairUnit { squad, target } => squad.send(|units, queue| Command::RepairUnit {
            units,
            target: UnitId(target),
            queue,
        }),
        LiveCmd::Accompany { squad, target } => squad.send(|units, queue| Command::Accompany {
            units,
            target: UnitId(target),
            queue,
        }),
        LiveCmd::Salvage { squad, building } => squad.send(|units, queue| Command::Salvage {
            units,
            building: BuildingId(building),
            queue,
        }),
        LiveCmd::Upgrade { player, building } => Request::SendCommand {
            player: PlayerId(player),
            command: Command::UpgradeBuilding {
                building: BuildingId(building),
            },
        },
        LiveCmd::Cancel { player, building } => Request::SendCommand {
            player: PlayerId(player),
            command: Command::Cancel {
                building: BuildingId(building),
            },
        },
        LiveCmd::Rally {
            player,
            building,
            tile,
            unit,
            clear,
        } => {
            let rally = match (tile, unit, clear) {
                (Some(t), _, _) => Some(aftermine_sim::Rally::Tile(parse_tile(&t)?)),
                (None, Some(u), _) => Some(aftermine_sim::Rally::Unit(UnitId(u))),
                (None, None, true) => None,
                (None, None, false) => bail!("pass --tile x,y, --unit N, or --clear"),
            };
            Request::SendCommand {
                player: PlayerId(player),
                command: Command::SetRally {
                    building: BuildingId(building),
                    rally,
                },
            }
        }
        LiveCmd::InjectWheel { delta } => Request::InjectEvent {
            event: RawEvent::Wheel { delta },
        },
        LiveCmd::InjectKey { key } => {
            // A tap: down then up, so held-key panning can't get stuck on.
            let key = parse_key(&key)?;
            return Ok(vec![
                Request::InjectEvent {
                    event: RawEvent::KeyDown { key },
                },
                Request::InjectEvent {
                    event: RawEvent::KeyUp { key },
                },
            ]);
        }
        LiveCmd::InjectKeyDown { key } => Request::InjectEvent {
            event: RawEvent::KeyDown {
                key: parse_key(&key)?,
            },
        },
        LiveCmd::InjectKeyUp { key } => Request::InjectEvent {
            event: RawEvent::KeyUp {
                key: parse_key(&key)?,
            },
        },
        LiveCmd::InjectChord { keys } => {
            let keys: Vec<Key> = keys
                .split('+')
                .map(|part| parse_key(part.trim()))
                .collect::<Result<_>>()?;
            if keys.is_empty() {
                bail!("a chord needs at least one key");
            }
            // Releasing in reverse keeps modifiers held around the core key.
            let mut requests: Vec<Request> = keys
                .iter()
                .map(|&key| Request::InjectEvent {
                    event: RawEvent::KeyDown { key },
                })
                .collect();
            requests.extend(keys.iter().rev().map(|&key| Request::InjectEvent {
                event: RawEvent::KeyUp { key },
            }));
            return Ok(requests);
        }
        LiveCmd::InjectText { text } => {
            // The shell filters ingest to printable ASCII; refusing here
            // tells the caller instead of silently dropping characters.
            if let Some(bad) = text.chars().find(|c| !('\u{20}'..='\u{7e}').contains(c)) {
                bail!("inject-text takes printable ASCII only (got {bad:?})");
            }
            return Ok(text
                .chars()
                .map(|ch| Request::InjectEvent {
                    event: RawEvent::Text { ch },
                })
                .collect());
        }
        LiveCmd::InjectMouseMove { x, y } => Request::InjectEvent {
            event: RawEvent::MouseMove { x, y },
        },
        LiveCmd::InjectMouseDown { button, x, y } => Request::InjectEvent {
            event: RawEvent::MouseDown {
                button: parse_mouse_button(&button)?,
                x,
                y,
            },
        },
        LiveCmd::InjectMouseUp { button, x, y } => Request::InjectEvent {
            event: RawEvent::MouseUp {
                button: parse_mouse_button(&button)?,
                x,
                y,
            },
        },
        LiveCmd::InjectClick { button, x, y } => {
            let button = parse_mouse_button(&button)?;
            // A click is a pair; the shell treats a lone down as a drag start.
            return Ok(vec![
                Request::InjectEvent {
                    event: RawEvent::MouseDown { button, x, y },
                },
                Request::InjectEvent {
                    event: RawEvent::MouseUp { button, x, y },
                },
            ]);
        }
        LiveCmd::InjectTap { x, y } => {
            // A tap is a pair, like a click; the lone down would read as a
            // finger resting on the glass.
            return Ok(vec![
                Request::InjectEvent {
                    event: RawEvent::TouchDown {
                        id: INJECTED_FINGER,
                        x,
                        y,
                    },
                },
                Request::InjectEvent {
                    event: RawEvent::TouchUp {
                        id: INJECTED_FINGER,
                        x,
                        y,
                    },
                },
            ]);
        }
        LiveCmd::InjectTouchDrag { from, to, steps } => {
            if !(1..=120).contains(&steps) {
                bail!("drag steps must be within 1..=120");
            }
            let (from_x, from_y) = parse_point(&from)?;
            let (to_x, to_y) = parse_point(&to)?;
            let mut requests = Vec::with_capacity(steps as usize + 2);
            requests.push(Request::InjectEvent {
                event: RawEvent::TouchDown {
                    id: INJECTED_FINGER,
                    x: from_x,
                    y: from_y,
                },
            });
            for step in 1..=steps {
                let t = step as f32 / steps as f32;
                requests.push(Request::InjectEvent {
                    event: RawEvent::TouchMove {
                        id: INJECTED_FINGER,
                        x: from_x + (to_x - from_x) * t,
                        y: from_y + (to_y - from_y) * t,
                    },
                });
            }
            requests.push(Request::InjectEvent {
                event: RawEvent::TouchUp {
                    id: INJECTED_FINGER,
                    x: to_x,
                    y: to_y,
                },
            });
            return Ok(requests);
        }
        LiveCmd::InjectPad { button, pad } => {
            // A press is a pair, like a key tap, so nothing stays held.
            let button = parse_wire_name(&button, "pad button")?;
            return Ok(vec![
                Request::InjectEvent {
                    event: RawEvent::PadDown { pad, button },
                },
                Request::InjectEvent {
                    event: RawEvent::PadUp { pad, button },
                },
            ]);
        }
        LiveCmd::InjectPadDown { button, pad } => Request::InjectEvent {
            event: RawEvent::PadDown {
                pad,
                button: parse_wire_name(&button, "pad button")?,
            },
        },
        LiveCmd::InjectPadUp { button, pad } => Request::InjectEvent {
            event: RawEvent::PadUp {
                pad,
                button: parse_wire_name(&button, "pad button")?,
            },
        },
        LiveCmd::InjectPadStick { stick, x, y, pad } => {
            if !((-1.0..=1.0).contains(&x) && (-1.0..=1.0).contains(&y)) {
                bail!("stick deflection runs from -1 to 1 (got {x}, {y})");
            }
            Request::InjectEvent {
                event: RawEvent::PadStick {
                    pad,
                    stick: parse_wire_name(&stick, "stick")?,
                    x,
                    y,
                },
            }
        }
        LiveCmd::InjectPadSwipe { x, y, pad } => Request::InjectEvent {
            event: RawEvent::PadSwipe { pad, x, y },
        },
        LiveCmd::InjectPadConnect { family, pad } => Request::InjectEvent {
            event: RawEvent::PadConnected {
                pad,
                family: parse_wire_name(&family, "pad family")?,
            },
        },
        LiveCmd::InjectPadDisconnect { pad } => Request::InjectEvent {
            event: RawEvent::PadDisconnected { pad },
        },
        LiveCmd::InjectDrag {
            from,
            to,
            steps,
            button,
        } => {
            if !(1..=120).contains(&steps) {
                bail!("drag steps must be within 1..=120");
            }
            let (from_x, from_y) = parse_point(&from)?;
            let (to_x, to_y) = parse_point(&to)?;
            let button = parse_mouse_button(&button)?;
            let mut requests = Vec::with_capacity(steps as usize + 2);
            requests.push(Request::InjectEvent {
                event: RawEvent::MouseDown {
                    button,
                    x: from_x,
                    y: from_y,
                },
            });
            for step in 1..=steps {
                let t = step as f32 / steps as f32;
                requests.push(Request::InjectEvent {
                    event: RawEvent::MouseMove {
                        x: from_x + (to_x - from_x) * t,
                        y: from_y + (to_y - from_y) * t,
                    },
                });
            }
            requests.push(Request::InjectEvent {
                event: RawEvent::MouseUp {
                    button,
                    x: to_x,
                    y: to_y,
                },
            });
            return Ok(requests);
        }
        LiveCmd::Screenshot { out } => Request::Screenshot { path: out },
        LiveCmd::CaptureSequence { .. } => {
            bail!("capture-sequence is executed directly, not mapped to requests")
        }
        LiveCmd::Digest { .. } => bail!("digest is executed directly, not mapped to requests"),
        LiveCmd::Overlay => Request::ToggleOverlay,
        LiveCmd::Load { path } => Request::LoadScenario { path },
        LiveCmd::SaveReplay { path } => Request::SaveReplay { path },
    }])
}

/// `value` rounded up to whole pixels.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "contact sheet sizes are small positive pixel counts"
)]
fn ceil_px(value: f32) -> u32 {
    value.ceil() as u32
}

/// Drives a capture run: advance, screenshot, repeat, then tile every
/// frame (quarter scale) into one contact sheet for reading motion at a
/// glance. Frames land as `frame-NNN.png` beside `sheet.png`.
pub(crate) fn capture_sequence(
    addr: &str,
    frames: u32,
    ticks_between: u64,
    present: bool,
    out: &std::path::Path,
) -> Result<()> {
    const SHEET_SCALE: f32 = 0.25;
    if !(2..=64).contains(&frames) {
        bail!("frames must be within 2..=64");
    }
    if present && ticks_between > aftermine_protocol::MAX_PRESENT_TICKS {
        bail!(
            "--present supports at most {} ticks between frames",
            aftermine_protocol::MAX_PRESENT_TICKS
        );
    }
    std::fs::create_dir_all(out)?;
    let out = out.canonicalize()?;
    let mut client = Client::connect(addr)?;
    let mut paths = Vec::new();
    for i in 0..frames {
        if i > 0 {
            let request = if present {
                Request::PresentTicks {
                    ticks: ticks_between,
                }
            } else {
                Request::AdvanceTicks {
                    ticks: ticks_between,
                }
            };
            client.call(request)?;
        }
        let path = out.join(format!("frame-{i:03}.png"));
        client.call(Request::Screenshot {
            path: Some(path.to_string_lossy().into_owned()),
        })?;
        paths.push(path);
    }

    let first = tiny_skia::Pixmap::decode_png(&std::fs::read(&paths[0])?)
        .context("decoding first frame")?;
    let tile_w = ceil_px(first.width() as f32 * SHEET_SCALE);
    let tile_h = ceil_px(first.height() as f32 * SHEET_SCALE);
    let columns = ceil_px((frames as f32).sqrt());
    let rows = frames.div_ceil(columns);
    let mut sheet = tiny_skia::Pixmap::new(columns * tile_w, rows * tile_h)
        .context("allocating contact sheet")?;
    for (i, path) in paths.iter().enumerate() {
        let frame = tiny_skia::Pixmap::decode_png(&std::fs::read(path)?)
            .with_context(|| format!("decoding {}", path.display()))?;
        let (col, row) = (
            u32::try_from(i).expect("frame counts fit in u32") % columns,
            u32::try_from(i).expect("frame counts fit in u32") / columns,
        );
        sheet.draw_pixmap(
            0,
            0,
            frame.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::from_scale(SHEET_SCALE, SHEET_SCALE)
                .post_translate((col * tile_w) as f32, (row * tile_h) as f32),
            None,
        );
    }
    let sheet_path = out.join("sheet.png");
    sheet.save_png(&sheet_path)?;
    eprintln!("wrote {} frames and {}", frames, sheet_path.display());
    Ok(())
}

#[cfg(test)]
mod tests;
