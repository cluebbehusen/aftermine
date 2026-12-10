//! What a bot may know.
//!
//! An [`ObservationData`] is the only input a bot policy receives. It is
//! serializable, and [`ObservationData::fog_honest`] builds it through the
//! player's own vision: visible enemies live, remembered buildings as ghosts,
//! remembered scrap amounts, anonymous team-shared salvage warnings, rounds
//! seen coming out of the fog, and the public buildings every seat knows of,
//! nothing else.
//!
//! Fog-honesty is enforced by explicit filtering, not trust:
//! `Vision` alone is not a safe boundary (the `State` behind it exposes
//! every player's economy), so the builder touches enemy state only
//! through visibility checks, vision memory and the public-building rule,
//! and a regression test pins the guarantee that other unseen enemy activity
//! cannot change a single serialized byte of a fog-honest observation.

use crate::ids::{BuildingId, PlayerId, Target, UnitId};
use crate::state::{Order, State};
use crate::stats::{BuildingKind, Domain, UnitKind};
use chassis::Tick;
use chassis::grid::TilePos;
use serde::{Deserialize, Serialize};

/// Schema version for serialized observation snapshots. It stays fixed
/// before launch; `docs/versioning.md` says what it will gate after.
pub const OBSERVATION_VERSION: u32 = 1;

/// An own passenger that remains alive but is unavailable for new assignments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CarriedUnitObs {
    /// Exact transport holding the passenger.
    pub carrier: UnitId,
    /// Passenger identity.
    pub id: UnitId,
    /// Passenger kind, for ordinary replacement valuation.
    pub kind: UnitKind,
    /// Current passenger health.
    pub hp: u32,
}

/// Where fire from out of sight or a hostile shell came down lately, or an
/// own shell was shot down, and the compass point the fire came from: never
/// who fired, or from how far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FireMark {
    /// Where it came down.
    pub tile: TilePos,
    /// The point it came from, seen from `tile`.
    pub from: chassis::compass::CompassPoint,
}

/// A direct round this seat's team saw come out of the fog lately: where it
/// came into sight, where it landed, the compass point it came from and what
/// fired it, as the round drawn over visible ground and the report heard
/// where it lands show them, never where the gun stood.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotMark {
    /// The first tile of the round's line the team saw.
    pub entry: TilePos,
    /// Where it landed.
    pub impact: TilePos,
    /// The point it came from, seen from `impact`.
    pub from: chassis::compass::CompassPoint,
    /// What fired it.
    pub shooter: crate::vision::Shooter,
    /// The tick of the latest such round.
    pub at: Tick,
}

impl FireMark {
    fn recent(state: &State, memory: &[crate::vision::RecentTile]) -> Vec<Self> {
        memory
            .iter()
            .filter(|recent| recent.expires_at > state.current_tick())
            .map(|recent| Self {
                tile: recent.tile,
                from: recent.from,
            })
            .collect()
    }
}

/// One unit as a bot sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitObs {
    /// Unit id (own units only carry meaning for command lowering; enemy
    /// ids are stable handles for targeting).
    pub id: UnitId,
    /// Owner.
    pub player: PlayerId,
    /// Kind.
    pub kind: UnitKind,
    /// Occupied tile. Deliberately tile- not position-resolution: policy
    /// decisions are macro decisions.
    pub tile: TilePos,
    /// Current hit points.
    pub hp: u32,
    /// Whether the unit is idle (own units only; always false for enemy
    /// observations — intent is not visible from outside).
    pub idle: bool,
    /// Scrap carried (own harvesters; zero otherwise).
    pub carrying: u32,
    /// The salvage node this unit is currently harvesting, if any (own units
    /// only; always `None` for allies and enemies).
    #[serde(default)]
    pub harvesting: Option<TilePos>,
    /// Sling room its riders occupy (own transports; zero otherwise).
    #[serde(default)]
    pub cargo: u8,
    /// The paid construction site this unit is approaching or building,
    /// including provisional scaffolds (own units only).
    pub site: Option<BuildingId>,
    /// The repair work of the current program, if it is repair work (own
    /// units only; always `None` for allies and enemies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<RepairWork>,
    /// Whether the airframe is parked on the ground. Unlike `idle` or
    /// `cargo` this is a physical fact anyone in sight can see, so it is
    /// reported for allies and enemies too. Always false for kinds that
    /// cannot land.
    #[serde(default)]
    pub grounded: bool,
    /// Ready point-defense charges, for kinds that carry point defense. Lit
    /// emitters show them, so like `grounded` they are reported for allies
    /// and enemies in sight too.
    #[serde(default)]
    pub charges: Option<u8>,
    /// The machine a drone flies for. Drones keep to their host, so anyone
    /// in sight can tell.
    #[serde(default)]
    pub host: Option<UnitId>,
    /// A host's drone bay.
    #[serde(default)]
    pub bay: Option<BayObs>,
    /// The compass step (of 256, see [`chassis::compass`]) the body faces.
    /// Anyone in sight sees which way a machine points, so like `grounded`
    /// it is reported for allies and enemies in sight too.
    #[serde(default)]
    pub heading: u8,
    /// Ticks each weapon still waits before it may fire, indexed like the
    /// kind's weapons: zero may fire on the next tick (see [`reload`]). A
    /// machine shows its reload as it charges, so like `heading` it is
    /// reported for allies and enemies in sight too.
    #[serde(default)]
    pub reload: [u32; crate::stats::MAX_WEAPONS],
}

/// Ticks each weapon slot still waits before it may fire, from a unit's
/// `cooldowns`: a weapon whose countdown reads one or zero after a tick may
/// fire on the next, since each tick counts down before it fires.
pub fn reload(cooldowns: [u32; crate::stats::MAX_WEAPONS]) -> [u32; crate::stats::MAX_WEAPONS] {
    cooldowns.map(|ticks| ticks.saturating_sub(1))
}

/// A built armed structure's [`reload`], as its gun shows it; `None` for one
/// with no gun or not yet built.
pub fn building_reload(b: &crate::state::Building) -> Option<u32> {
    (b.built() && !b.stats().weapons.is_empty()).then(|| b.cooldown.saturating_sub(1))
}

/// What kind of repair work an own worker's program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairWork {
    /// Voluntary building or unit repair: a weld or repair its owner
    /// ordered, or an escort mending its party.
    Ordered,
    /// Tending on its own: walking a patrol leg or a trip out from an idle
    /// post, welding the wounded machines it finds. Busy, but no command of
    /// the owner's chose its patient.
    Tending,
}

/// A drone bay as an observer sees it. Docked drones ride on the hull, so
/// anyone in sight counts them; only the owner sees what is on order and
/// whether the bay refills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BayObs {
    /// Drones resting on the hull.
    pub docked: u8,
    /// Drones paid for and waiting to be built (owner only).
    pub ordered: Option<u8>,
    /// Whether the bay orders drones itself (owner only).
    pub autofill: Option<bool>,
}

impl BayObs {
    fn of(bay: crate::state::DroneBay, own: bool) -> Self {
        Self {
            docked: bay.docked,
            ordered: own.then_some(bay.ordered),
            autofill: own.then_some(bay.autofill),
        }
    }
}

impl UnitObs {
    /// The movement layer this body occupies right now: a grounded
    /// airframe is a ground body for targeting and matchups, whatever its
    /// kind flies as. Routing and procurement keep reading the kind's
    /// domain because the next flight is planned in the air.
    pub fn body_domain(&self) -> Domain {
        if self.grounded {
            Domain::Ground
        } else {
            self.kind.stats().domain
        }
    }
}

/// One building as a bot sees it. Enemy entries may be memories: `seen`
/// distinguishes live sight from a ghost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildingObs {
    /// A paid plan whose ground is not yet verified; it has no physical occupancy.
    pub provisional: bool,
    /// Building id.
    pub id: BuildingId,
    /// Owner.
    pub player: PlayerId,
    /// Kind.
    pub kind: BuildingKind,
    /// Footprint anchor.
    pub anchor: TilePos,
    /// Hit points — for ghosts, as last seen.
    pub hp: u32,
    /// Whether construction had finished — for ghosts, as last seen.
    pub built: bool,
    /// Live sight right now (false = remembered ghost).
    pub seen: bool,
    /// Upgrade-ladder rung (0 = base) — for ghosts, as last seen.
    #[serde(default)]
    pub tier: u8,
    /// A built armed structure's [`building_reload`] while in sight; `None`
    /// for ghosts and structures with no gun.
    #[serde(default)]
    pub reload: Option<u32>,
}

/// Ticks before an aircraft leaves over which an Airworks opens its bay:
/// opening through the first half, standing open through the second.
pub const AIRWORKS_BAY_TICKS: u32 = 12;

/// What a producer's machinery shows anyone who sees it at work. The unit
/// in training and its progress never show, except that an Airworks opens
/// its bay over the last [`AIRWORKS_BAY_TICKS`] before the aircraft leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Works {
    /// Training the front of its queue.
    Training,
    /// An Airworks opening its bay for the aircraft it is finishing.
    BayOpening,
    /// An Airworks with its bay open for the aircraft about to leave.
    BayOpen,
}

impl Works {
    /// What `b`'s machinery shows; `None` while it stands idle, as it does
    /// once its front unit is finished but not yet out.
    pub fn of(b: &crate::state::Building) -> Option<Self> {
        if !b.built() {
            return None;
        }
        let unit = *b.queue.front()?;
        let left = unit
            .stats()
            .train_ticks
            .saturating_sub(b.training_progress());
        if left == 0 {
            None
        } else if b.kind != BuildingKind::Airworks || left > AIRWORKS_BAY_TICKS {
            Some(Self::Training)
        } else if left > AIRWORKS_BAY_TICKS / 2 {
            Some(Self::BayOpening)
        } else {
            Some(Self::BayOpen)
        }
    }
}

/// Serializable player knowledge, independent of derived navigation inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationData {
    /// Schema version ([`OBSERVATION_VERSION`]).
    pub version: u32,
    /// Sim tick this was taken at.
    pub tick: Tick,
    /// Whose eyes these are.
    pub me: PlayerId,
    /// Own bank.
    pub scrap: u32,
    /// Map width in tiles.
    pub map_width: i32,
    /// Map height in tiles.
    pub map_height: i32,
    /// Own units, id order.
    pub my_units: Vec<UnitObs>,
    /// Own carried passengers, ordered by carrier then passenger id. They are
    /// not commandable inventory and reveal no allied or hostile manifests.
    pub my_carried_units: Vec<CarriedUnitObs>,
    /// Own buildings (queue lengths matter for production decisions).
    pub my_buildings: Vec<BuildingObs>,
    /// Training queue contents per own building, aligned with
    /// `my_buildings`.
    pub my_queues: Vec<Vec<UnitKind>>,
    /// Current progress of the front training item per own building, aligned
    /// with `my_buildings` and `my_queues`. Empty queues report zero.
    pub my_queue_progress: Vec<u32>,
    /// Construction work done on each own unfinished site or upgrade, aligned
    /// with `my_buildings`, as the owner sees it on the site. A built
    /// building reports zero.
    pub my_build_progress: Vec<u32>,
    /// Active repair targets of own workers, tending welds included, sorted
    /// by worker id. Allied and hostile programs remain opaque even when
    /// their bodies are visible.
    pub my_repair_targets: Vec<(UnitId, Target)>,
    /// Teammates' units: always in team sight, never commandable. Their
    /// intent is as opaque as an enemy's.
    pub ally_units: Vec<UnitObs>,
    /// Teammates' buildings.
    pub ally_buildings: Vec<BuildingObs>,
    /// Enemy units this bot can currently justify knowing about.
    pub enemy_units: Vec<UnitObs>,
    /// Enemy buildings — live where seen, ghosts where remembered.
    pub enemy_buildings: Vec<BuildingObs>,
    /// Row-major current team-visibility mask. Unlike `explored`, this may
    /// become false again after a scout leaves. Policies use it to distinguish
    /// fresh negative evidence from remembered terrain.
    pub visible: Vec<bool>,
    /// Row-major fog exploration mask. This is the exact knowledge boundary
    /// for deferred placement: a bot may assume unknown routes continue, but
    /// it may not promise a foundation on a tile its team has never seen.
    pub explored: Vec<bool>,
    /// Scrap nodes as known: `(tile, amount)`, with remembered amounts.
    /// Sorted by (y, x).
    pub known_scrap: Vec<(TilePos, u32)>,
    /// Impassable terrain on explored tiles (rock, peaks, pits, and cliffs);
    /// terrain is static, so once seen it is known forever. What placement
    /// and staging decisions steer around; sorted by (y, x).
    pub known_rock: Vec<TilePos>,
    /// Derelict Extractor frame anchors discovered through any footprint
    /// tile. Frames are map facts and never move.
    #[serde(default)]
    pub known_frames: Vec<TilePos>,
    /// Wreck salvage as known: `(tile, amount)`, with remembered amounts.
    /// Sorted by (y, x).
    pub known_wrecks: Vec<(TilePos, u32)>,
    /// Recent allied damage or loss from out of sight that leaves its
    /// ground unsafe for autonomous salvage: anonymous team-shared warning
    /// tiles with the point the fire came from, already bounded and expired
    /// by the authoritative vision system. Sorted by
    /// (y, x, compass point).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub salvage_incidents: Vec<FireMark>,
    /// Radar blips: unidentified hostile contacts and their domains inside
    /// an allied radar ring but out of sight. In
    /// [`crate::vision::RadarContact::sort_key`] order.
    pub blips: Vec<crate::vision::RadarContact>,
    /// Hostile buildings every seat knows of regardless of fog, such as
    /// Deep Bores. Sorted by (y, x, owner).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_buildings: Vec<crate::vision::PublicBuilding>,
    /// Impact tiles of hostile shells this seat can currently justify
    /// seeing (fog-honest: the impact tile must be visible). Sorted by
    /// (y, x).
    pub incoming_shells: Vec<TilePos>,
    /// Tiles where hostile shells this seat's team saw land came down
    /// lately, with the point each came from, so fire from out of sight
    /// stays known between shells. Bounded and expired by the authoritative
    /// vision system; sorted by (y, x, compass point).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shell_impacts: Vec<FireMark>,
    /// Where this seat's team lately saw its own shells shot down by a point
    /// defender out of sight, with the point the shot came from. Bounded and
    /// expired by the authoritative vision system; sorted by (y, x, compass
    /// point).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub downed_shells: Vec<FireMark>,
    /// Direct rounds this seat's team lately saw come out of the fog.
    /// Bounded and expired by the authoritative vision system; sorted by
    /// (impact y, x, entry y, x, compass point, shooter).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fog_shots: Vec<ShotMark>,
    /// Magazines this seat may know of, in building-id order: its team's
    /// in full, hostile ones' loaded rounds, round in assembly and deck
    /// while in sight.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub magazines: Vec<crate::strike::KnownMagazine>,
    /// Warheads in flight this seat may know of, in id order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warheads: Vec<crate::strike::KnownWarhead>,
    /// Producers at work that this seat sees, its own and allied ones
    /// included, in building-id order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub works: Vec<(BuildingId, Works)>,
}

impl ObservationData {
    /// The active own repair program, if the observation contains one.
    pub fn repair_target(&self, unit: UnitId) -> Option<Target> {
        self.my_repair_targets
            .binary_search_by_key(&unit, |(worker, _)| *worker)
            .ok()
            .map(|index| self.my_repair_targets[index].1)
    }

    /// Exact progress for one own building's front training item. Malformed
    /// alignment or progress outside the front item's legal range yields no
    /// timing evidence.
    pub fn own_queue_progress(&self, index: usize) -> Option<u32> {
        if self.my_buildings.len() != self.my_queues.len()
            || self.my_queue_progress.len() != self.my_buildings.len()
        {
            return None;
        }
        let progress = *self.my_queue_progress.get(index)?;
        match self.my_queues.get(index)?.first() {
            Some(kind) if progress <= kind.stats().train_ticks => Some(progress),
            None if progress == 0 => Some(0),
            Some(_) | None => None,
        }
    }

    /// Construction work done on one own building, by its index in
    /// `my_buildings`. Malformed alignment yields none.
    pub fn own_build_progress(&self, index: usize) -> Option<u32> {
        if self.my_build_progress.len() != self.my_buildings.len() {
            return None;
        }
        self.my_build_progress.get(index).copied()
    }

    /// Whether `tile` is known impassable terrain: a binary search of
    /// `known_rock`, which is sorted by (y, x).
    pub fn known_rock_at(&self, tile: TilePos) -> bool {
        self.known_rock
            .binary_search_by_key(&(tile.y, tile.x), |p| (p.y, p.x))
            .is_ok()
    }

    /// Whether `tile` holds a known scrap node: a binary search of
    /// `known_scrap`.
    pub fn known_scrap_at(&self, tile: TilePos) -> bool {
        self.known_scrap
            .binary_search_by_key(&(tile.y, tile.x), |(p, _)| (p.y, p.x))
            .is_ok()
    }

    /// Whether `tile` has ever been seen by this seat's team.
    pub fn explored(&self, tile: TilePos) -> bool {
        self.mask_value(&self.explored, tile)
    }

    /// Whether `tile` is in this seat's current team vision.
    pub fn visible(&self, tile: TilePos) -> bool {
        self.mask_value(&self.visible, tile)
    }

    fn mask_value(&self, mask: &[bool], tile: TilePos) -> bool {
        if tile.x < 0 || tile.y < 0 || tile.x >= self.map_width || tile.y >= self.map_height {
            return false;
        }
        let Ok(width) = usize::try_from(self.map_width) else {
            return false;
        };
        let Ok(x) = usize::try_from(tile.x) else {
            return false;
        };
        let Ok(y) = usize::try_from(tile.y) else {
            return false;
        };
        y.checked_mul(width)
            .and_then(|row| row.checked_add(x))
            .and_then(|index| mask.get(index))
            .copied()
            .unwrap_or(false)
    }

    /// The fair view: own side in full, the enemy only as this player's
    /// vision can currently justify — live where visible, ghost memory
    /// where remembered, absent where never seen.
    pub fn fog_honest(state: &State, me: PlayerId) -> Self {
        let mut obs = Self::base(state, me);
        let vision = state.vision(me);
        for u in state.units() {
            if u.hp == 0 {
                continue;
            }
            if u.player == me {
                obs.my_units.push(own_unit(state, u));
                obs.observe_own_cargo(u);
                if let Some(target) = own_repair_target(&u.order) {
                    obs.my_repair_targets.push((u.id, target));
                }
            } else if !state.hostile(me, u.player) {
                // Teammates stamp this player's vision, so they are
                // always in sight by construction.
                obs.ally_units.push(enemy_unit(u));
            } else if vision.sees_unit(u) {
                obs.enemy_units.push(enemy_unit(u));
            }
        }
        for b in state.buildings() {
            if b.player == me {
                obs.my_buildings.push(own_building(b));
                obs.my_queues.push(b.queue.iter().copied().collect());
                obs.my_queue_progress.push(if b.queue.is_empty() {
                    0
                } else {
                    b.training_progress()
                });
                obs.my_build_progress
                    .push(b.construction_progress().unwrap_or(0));
            } else if !state.hostile(me, b.player) {
                obs.ally_buildings.push(BuildingObs {
                    provisional: b.provisional(),
                    id: b.id,
                    player: b.player,
                    kind: b.kind,
                    anchor: b.anchor,
                    hp: b.hp,
                    built: b.built(),
                    seen: true,
                    tier: b.tier,
                    reload: building_reload(b),
                });
            } else if b.tiles().any(|t| vision.visible(t)) && state.building_apparent(me, b) {
                obs.enemy_buildings.push(BuildingObs {
                    provisional: b.provisional(),
                    id: b.id,
                    player: b.player,
                    kind: b.kind,
                    anchor: b.anchor,
                    hp: b.hp,
                    built: b.built(),
                    seen: true,
                    tier: b.tier,
                    reload: building_reload(b),
                });
            } else {
                continue;
            }
            if let Some(works) = Works::of(b) {
                obs.works.push((b.id, works));
            }
        }
        // Retained mines can be memories even on currently visible ground.
        for ghost in vision.ghosts() {
            let observed = obs.enemy_buildings.iter().any(|b| {
                b.player == ghost.owner
                    && b.kind == ghost.kind
                    && b.anchor == ghost.anchor
                    && b.seen
            });
            if !observed {
                obs.enemy_buildings.push(BuildingObs {
                    // Ghosts carry no live id contract; the anchor is the
                    // stable handle. Id 0 would collide with a real
                    // building, so use the sentinel ceiling.
                    id: BuildingId(u32::MAX),
                    provisional: false,
                    player: ghost.owner,
                    kind: ghost.kind,
                    anchor: ghost.anchor,
                    hp: ghost.hp,
                    built: ghost.built,
                    seen: false,
                    tier: ghost.tier,
                    reload: None,
                });
            }
        }
        obs.enemy_buildings
            .sort_by_key(|b| (b.anchor.y, b.anchor.x, b.player));
        // Remembered salvage: what this player last saw, everywhere. Terrain
        // is static, so explored is knowledge enough. Walk row slices rather
        // than point accessors so each fog bit is read once; frames get their
        // own pass below.
        for y in 0..state.map().height() {
            let (visible, explored, scrap_mem, wreck_mem) = vision.rows(y).expect("row in range");
            let tiles = state.map().grid().row(y).expect("row in range");
            obs.visible.extend_from_slice(visible);
            obs.explored.extend_from_slice(explored);
            for ((column, tile), x) in tiles.iter().enumerate().zip(0..) {
                let pos = TilePos::new(x, y);
                let seen = visible[column];
                let known = explored[column];
                let amount = if seen { tile.scrap } else { scrap_mem[column] };
                if amount > 0 {
                    obs.known_scrap.push((pos, amount));
                }
                let wreck = if seen { tile.wreck } else { wreck_mem[column] };
                if wreck > 0 {
                    obs.known_wrecks.push((pos, wreck));
                }
                if known && tile.terrain.blocks_ground() {
                    obs.known_rock.push(pos);
                }
            }
        }
        // Frames are authored in row-major order, which this pass preserves.
        for frame in state.map().extractor_frames() {
            if (0..2).any(|dy| (0..2).any(|dx| vision.explored(frame.offset(dx, dy)))) {
                obs.known_frames.push(*frame);
            }
        }
        // Blips carry a tile and a domain only, so they pass through
        // unfiltered.
        obs.blips = vision.contacts().to_vec();
        obs.incoming_shells = incoming_shells(state, me);
        obs.magazines = state.known_magazines(me);
        obs.warheads = state.known_warheads(me);
        obs
    }

    fn base(state: &State, me: PlayerId) -> Self {
        Self {
            version: OBSERVATION_VERSION,
            tick: state.current_tick(),
            me,
            scrap: state.player(me).scrap,
            map_width: state.map().width(),
            map_height: state.map().height(),
            my_units: Vec::new(),
            my_carried_units: Vec::new(),
            my_buildings: Vec::new(),
            my_queues: Vec::new(),
            my_queue_progress: Vec::new(),
            my_build_progress: Vec::new(),
            ally_units: Vec::new(),
            my_repair_targets: Vec::new(),
            ally_buildings: Vec::new(),
            enemy_units: Vec::new(),
            enemy_buildings: Vec::new(),
            visible: Vec::new(),
            explored: Vec::new(),
            known_scrap: Vec::new(),
            known_rock: Vec::new(),
            known_frames: Vec::new(),
            known_wrecks: Vec::new(),
            salvage_incidents: unseen_fire(state, me),
            blips: Vec::new(),
            public_buildings: hostile_public_buildings(state, me),
            incoming_shells: Vec::new(),
            shell_impacts: shell_impacts(state, me),
            downed_shells: downed_shells(state, me),
            fog_shots: fog_shots(state, me),
            magazines: Vec::new(),
            warheads: Vec::new(),
            works: Vec::new(),
        }
    }
}

/// Impact tiles of the hostile shells in flight whose impact tile `me`
/// sees, sorted by (y, x).
pub fn incoming_shells(state: &State, me: PlayerId) -> Vec<TilePos> {
    let vision = state.vision(me);
    let mut tiles: Vec<TilePos> = state
        .shells()
        .iter()
        .filter(|shell| state.hostile(me, shell.player))
        .map(|shell| TilePos::containing(shell.impact))
        .filter(|tile| vision.visible(*tile))
        .collect();
    tiles.sort_by_key(|tile| (tile.y, tile.x));
    tiles
}

/// Where `me`'s team lately took fire from out of sight that still leaves
/// salvage there unsafe, with the point it came from, sorted by
/// (y, x, compass point).
pub fn unseen_fire(state: &State, me: PlayerId) -> Vec<FireMark> {
    FireMark::recent(state, state.vision(me).salvage_incidents())
}

/// Where hostile shells `me`'s team saw land came down and are still
/// remembered, with the point each came from, sorted by
/// (y, x, compass point).
pub fn shell_impacts(state: &State, me: PlayerId) -> Vec<FireMark> {
    FireMark::recent(state, state.vision(me).shell_impacts())
}

/// Where `me`'s team lately saw its own shells shot down by a point defender
/// out of sight, with the point each shot came from, sorted by (y, x,
/// compass point).
pub fn downed_shells(state: &State, me: PlayerId) -> Vec<FireMark> {
    FireMark::recent(state, state.vision(me).downed_shells())
}

/// The direct rounds `me`'s team lately saw come out of the fog, sorted by
/// (impact y, x, entry y, x, compass point, shooter).
pub fn fog_shots(state: &State, me: PlayerId) -> Vec<ShotMark> {
    let lasts = crate::stats::RULES.fog_shot_memory_ticks + 1;
    state
        .vision(me)
        .fog_shots()
        .iter()
        .filter(|shot| shot.expires_at > state.current_tick())
        .map(|shot| ShotMark {
            entry: shot.entry,
            impact: shot.impact,
            from: shot.from,
            shooter: shot.shooter,
            at: shot.expires_at.saturating_sub(lasts),
        })
        .collect()
}

/// The public buildings hostile to `me`, sorted by (y, x, owner). Own and
/// allied ones are already full rows.
pub fn hostile_public_buildings(state: &State, me: PlayerId) -> Vec<crate::vision::PublicBuilding> {
    let mut public: Vec<_> = state
        .public_buildings()
        .filter(|building| state.hostile(me, building.owner))
        .collect();
    public.sort_by_key(|building| (building.anchor.y, building.anchor.x, building.owner.0));
    public
}

impl ObservationData {
    fn observe_own_cargo(&mut self, carrier: &crate::state::Unit) {
        let start = self.my_carried_units.len();
        self.my_carried_units
            .extend(carrier.cargo.iter().map(|rider| CarriedUnitObs {
                carrier: carrier.id,
                id: rider.id,
                kind: rider.kind,
                hp: rider.hp,
            }));
        self.my_carried_units[start..].sort_unstable_by_key(|rider| rider.id);
    }
}

fn own_repair_target(order: &Order) -> Option<Target> {
    match order {
        Order::Repair { building } => Some(Target::Building(*building)),
        Order::Tend { weld, .. } => *weld,
        _ => order.torch().map(Target::Unit),
    }
}

fn own_unit(state: &State, u: &crate::state::Unit) -> UnitObs {
    let site = match u.order {
        Order::Build { site } => Some(site),
        Order::Found { kind, anchor } => state
            .buildings()
            .iter()
            .find(|b| b.player == u.player && b.kind == kind && b.anchor == anchor && !b.built())
            .map(|b| b.id),
        _ => None,
    };
    UnitObs {
        id: u.id,
        player: u.player,
        kind: u.kind,
        tile: u.tile(),
        hp: u.hp,
        idle: u.order == Order::Idle,
        carrying: u.carrying(),
        harvesting: match u.order {
            Order::Harvest { node, .. } => Some(node),
            _ => None,
        },
        cargo: u.cargo.iter().map(|r| r.kind.stats().transport_size).sum(),
        site,
        repair: if matches!(u.order, Order::Tend { .. }) {
            Some(RepairWork::Tending)
        } else {
            own_repair_target(&u.order).map(|_| RepairWork::Ordered)
        },
        grounded: u.landed(),
        charges: u.point_defense.map(|held| held.charges),
        host: u.host,
        bay: u.bay.map(|bay| BayObs::of(bay, true)),
        heading: u.heading,
        reload: reload(u.cooldowns),
    }
}

fn enemy_unit(u: &crate::state::Unit) -> UnitObs {
    UnitObs {
        id: u.id,
        player: u.player,
        kind: u.kind,
        tile: u.tile(),
        hp: u.hp,
        idle: false,      // enemy intent is not observable
        carrying: 0,      // nor their cargo manifests
        harvesting: None, // nor their work orders
        cargo: 0,         // a sealed sling shows nothing
        site: None,       // nor their work orders
        repair: None,
        grounded: u.landed(),
        charges: u.point_defense.map(|held| held.charges),
        host: u.host,
        bay: u.bay.map(|bay| BayObs::of(bay, false)),
        heading: u.heading,
        reload: reload(u.cooldowns),
    }
}

fn own_building(b: &crate::state::Building) -> BuildingObs {
    BuildingObs {
        provisional: b.provisional(),
        id: b.id,
        player: b.player,
        kind: b.kind,
        anchor: b.anchor,
        hp: b.hp,
        built: b.built(),
        seen: true,
        tier: b.tier,
        reload: building_reload(b),
    }
}

#[cfg(test)]
mod tests;
