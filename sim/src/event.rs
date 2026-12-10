//! Events: what a tick did, reported outward.
//!
//! Events are *output only* — the sim never reads them back, so they can be
//! dropped freely (headless fast-forward ignores them; the shell turns them
//! into flashes and sounds; tests assert on them). They are not part of the
//! state hash.

use crate::command::RejectReason;
use crate::ids::{BuildingId, PlayerId, Target, UnitId, WarheadId};
use crate::state::GameResult;
use crate::stats::{BuildingKind, UnitKind};
use chassis::Tick;
use chassis::fx::Vec2Fx;
use chassis::grid::TilePos;
use serde::{Deserialize, Serialize};

/// A unit's physical pose when its projectile leaves the weapon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitLaunchPose {
    /// The firing chassis, retained even if it dies during the volley.
    pub kind: UnitKind,
    /// Compass heading before subsequent movement or egress steering.
    pub heading: u8,
}

impl From<&crate::state::Unit> for UnitLaunchPose {
    fn from(unit: &crate::state::Unit) -> Self {
        Self {
            kind: unit.kind,
            heading: unit.heading,
        }
    }
}

/// Something noteworthy that happened during a tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A production building finished a unit.
    UnitTrained {
        /// The building that completed it.
        building: BuildingId,
        /// The new unit.
        unit: UnitId,
        /// Its kind.
        kind: UnitKind,
        /// Its owner.
        player: PlayerId,
    },
    /// A unit was destroyed.
    UnitDied {
        /// The casualty.
        unit: UnitId,
        /// Its kind.
        kind: UnitKind,
        /// Its owner.
        player: PlayerId,
        /// Where it died (for shell effects).
        pos: Vec2Fx,
        /// Whether it died as a ground body: a parked airframe has no
        /// altitude to fall from, and its corpse is gone by the time the
        /// event is read.
        grounded: bool,
    },
    /// A destroyed aircraft reached its scheduled impact point.
    AircraftImpacted {
        /// Identity and trajectory retained after removal of the aircraft.
        crash: crate::state::AircraftCrash,
    },
    /// A machine climbed aboard a transport and left the world's unit
    /// list until it is set down again.
    UnitBoarded {
        /// The carrier.
        transport: UnitId,
        /// The rider.
        unit: UnitId,
        /// Their shared owner.
        player: PlayerId,
    },
    /// A transport set a carried machine down on open ground.
    UnitUnloaded {
        /// The carrier.
        transport: UnitId,
        /// The rider.
        unit: UnitId,
        /// Their shared owner.
        player: PlayerId,
        /// The tile it stands on now.
        at: TilePos,
    },
    /// A buried charge went off under hostile ground movement or construction.
    ChargeDetonated {
        /// The charge that fired.
        building: BuildingId,
        /// Its owner.
        player: PlayerId,
        /// The blast center.
        at: Vec2Fx,
    },
    /// A building was destroyed.
    BuildingDestroyed {
        /// The casualty.
        building: BuildingId,
        /// What it was.
        kind: BuildingKind,
        /// Its owner.
        player: PlayerId,
        /// Its upgrade tier when it fell, including an upgrade bought that
        /// tick.
        tier: u8,
        /// Its center (for shell effects).
        pos: Vec2Fx,
    },
    /// A machine was dismantled at its owner's Crucible: deliberate, not a
    /// loss. It leaves no wreck, and stat screens must not count it among
    /// casualties.
    UnitRetired {
        /// The dismantled machine.
        unit: UnitId,
        /// What it was.
        kind: UnitKind,
        /// Its owner, who banks the refund and the cargo.
        player: PlayerId,
        /// Where it stood.
        pos: Vec2Fx,
        /// The Crucible that took it apart.
        crucible: BuildingId,
        /// Its hp as it came apart, after the tick's damage.
        hp: u32,
        /// Scrap credited for the machine itself, by that hp.
        refund: u32,
        /// Scrap credited from its cargo, banked like a delivery.
        cargo: u32,
    },
    /// A building was taken apart by its own crew — deliberate, not a
    /// loss: no wreck, no scorch, and stat screens must not count it
    /// among casualties.
    BuildingSalvaged {
        /// The dismantled building.
        building: BuildingId,
        /// Its owner (also the refund's recipient).
        player: PlayerId,
        /// Its center (for shell effects).
        pos: Vec2Fx,
        /// Total scrap the whole salvage credited, refunded production
        /// queue excluded.
        refund: u32,
    },
    /// A hitscan weapon fired, including blind misses. Positions survive
    /// the target's removal and never require identifying a concealed victim.
    AttackHit {
        /// Who fired.
        attacker: UnitId,
        /// What fired — carried in the event because presentation may run
        /// after the attacker itself died this tick.
        attacker_kind: crate::stats::UnitKind,
        /// Which weapon slot fired (0 = primary), so presentation reads
        /// the exact weapon's stats instead of guessing across the list.
        weapon: usize,
        /// Identified intended target; absent for blind fire, even on a hit.
        target: Option<Target>,
        /// Muzzle position at fire time.
        attacker_pos: Vec2Fx,
        /// Impact point at fire time.
        target_pos: Vec2Fx,
    },
    /// Combat damage was applied. Notification evidence for the victim's owner,
    /// without identifying either combatant to other players.
    DamageTaken {
        /// The owner receiving damage.
        player: PlayerId,
        /// The damaged entity's position.
        pos: Vec2Fx,
    },
    /// A standing Reclaimer, Extractor, Foundry or smelting Crucible paid into
    /// the bank. Refunds and recovery grants are not income and raise no such
    /// event.
    ScrapCredited {
        /// The receiving player.
        player: PlayerId,
        /// Scrap added to the bank, before the bank's saturation.
        amount: u32,
    },
    /// A harvester delivered its load.
    ScrapDeposited {
        /// Worker releasing its load.
        unit: UnitId,
        /// Foundry receiving the cargo.
        foundry: BuildingId,
        /// The receiving player.
        player: PlayerId,
        /// Scrap added to the bank.
        amount: u32,
    },
    /// A wounded machine received hp from one repair source.
    ///
    /// This reports only hp accepted by the shared resolver after damage
    /// and max-hp clamping. It is output telemetry, not replay input.
    UnitRepaired {
        /// The repaired machine.
        unit: UnitId,
        /// The machine's owner.
        player: PlayerId,
        /// What supplied the repair.
        source: UnitRepairSource,
        /// Hp actually accepted from this source.
        amount: u32,
    },
    /// A completed structure received hp from a Repair Bay aura.
    ///
    /// This reports only hp accepted by the shared damage-first work
    /// resolver. It is output telemetry, not replay input.
    BuildingRepaired {
        /// The repaired structure.
        building: BuildingId,
        /// The structure's owner.
        player: PlayerId,
        /// The Repair Bay supplying the pulse.
        repair_bay: BuildingId,
        /// Hp actually accepted from this pulse.
        amount: u32,
    },
    /// A turret fired (positions carried for presentation, like
    /// [`Event::AttackHit`]).
    TurretFired {
        /// The firing turret.
        turret: crate::ids::BuildingId,
        /// What kind of turret — carried in the event because the
        /// building may be rubble by the time presentation looks it up
        /// (a Bastion destroyed the tick it fires still booms).
        kind: crate::stats::BuildingKind,
        /// Upgrade tier when the weapon fired, before damage resolves.
        tier: u8,
        /// Identified intended target; absent for blind fire, even on a hit.
        target: Option<Target>,
        /// Muzzle position.
        turret_pos: chassis::fx::Vec2Fx,
        /// Impact position.
        target_pos: chassis::fx::Vec2Fx,
    },
    /// A shell left its gun: real flight, resolving at `arrival`.
    ShellLaunched {
        /// The gun itself — a unit's mount or a building's emplacement;
        /// presentation turns it toward the work.
        shooter: crate::ids::Target,
        /// Fire-time chassis pose; building emplacements have no unit pose.
        unit_pose: Option<UnitLaunchPose>,
        /// Identified target at launch; absent for blind fire.
        target: Option<Target>,
        /// The firing seat.
        player: PlayerId,
        /// Muzzle position.
        from: Vec2Fx,
        /// Where it will land.
        to: Vec2Fx,
        /// Ticks of flight ahead of it.
        flight: u64,
    },
    /// A shell arrived and resolved.
    ShellLanded {
        /// The seat that fired it, so presentation can tell a hostile
        /// impact from a friendly one. Never names a sufferer.
        player: PlayerId,
        /// Which movement domains the splash can hurt — a ground-only
        /// shell near a flyer is noise, not an attack.
        targets: crate::stats::DomainMask,
        /// Impact point.
        at: Vec2Fx,
        /// Splash radius, when the shell splashes.
        splash: Option<chassis::fx::Fx>,
    },
    /// A point defender shot a hostile shell down in flight: it left the
    /// world without landing, splashing, or reporting [`Event::ShellLanded`].
    ShellIntercepted {
        /// The machine that spent a charge.
        defender: UnitId,
        /// Its owner.
        defender_player: PlayerId,
        /// Where it stood.
        defender_pos: Vec2Fx,
        /// The seat that fired the shell.
        player: PlayerId,
        /// The gun that launched it, which may be dead by now.
        shooter: Target,
        /// The shell's payload.
        kind: crate::stats::ProjectileKind,
        /// The shell's ground-track position when it was stopped.
        at: Vec2Fx,
        /// Where it would have landed.
        impact: Vec2Fx,
        /// The tick it would have landed on.
        arrival: Tick,
    },
    /// A construction site reached full function.
    BuildingCompleted {
        /// The finished building.
        building: crate::ids::BuildingId,
        /// Its owner.
        player: crate::ids::PlayerId,
        /// What it is.
        kind: crate::stats::BuildingKind,
        /// Its upgrade tier; above zero, an upgrade finished rather than a
        /// new structure.
        tier: u8,
    },
    /// An unfinished site was cancelled and its owner received a refund.
    BuildCancelled {
        /// The removed site.
        building: crate::ids::BuildingId,
        /// Its owner.
        player: crate::ids::PlayerId,
        /// Scrap returned: full cost before the first construction tick,
        /// otherwise cost x hp / `max_hp` at cancel time.
        refund: u32,
    },
    /// An upgrade was cancelled: the building stepped back to the rung it
    /// left, in service again, and its owner received the full price.
    UpgradeCancelled {
        /// The building.
        building: crate::ids::BuildingId,
        /// Its owner.
        player: crate::ids::PlayerId,
        /// What it is.
        kind: crate::stats::BuildingKind,
        /// The rung it stands on again.
        tier: u8,
        /// Its health on that rung as the cancel left it.
        hp: u32,
        /// Scrap returned: the upgrade's full price.
        refund: u32,
    },
    /// A command was dropped instead of applied.
    CommandRejected {
        /// The issuer.
        player: PlayerId,
        /// Why.
        reason: RejectReason,
    },
    /// A unit ended an order without doing what it was asked: it stopped as
    /// close as it could get to an unreachable goal, or it gave the order up.
    /// Fired so shells can say so instead of leaving the player wondering.
    OrderStalled {
        /// The unit that stopped.
        unit: UnitId,
        /// Its owner (shells filter to the local player).
        player: PlayerId,
        /// Where it stood when it stopped.
        pos: Vec2Fx,
        /// Why the order ended — own-state facts only (routes, banks,
        /// footing); a reason must never reveal what fog hides.
        reason: StallReason,
    },
    /// The match ended.
    GameOver {
        /// The final outcome.
        result: GameResult,
    },
    /// A seat conceded. Its machines play on as remnants; the victory
    /// check stops counting its Foundries the same tick.
    PlayerResigned {
        /// The seat that gave up.
        player: PlayerId,
    },
    /// An autofilling magazine bought its next round.
    RoundAutofilled {
        /// The magazine building.
        building: BuildingId,
        /// Its owner, who paid.
        player: PlayerId,
        /// Its kind.
        kind: crate::stats::BuildingKind,
        /// Scrap paid.
        cost: u32,
    },
    /// A magazine finished assembling a round.
    RoundAssembled {
        /// The magazine building.
        building: BuildingId,
        /// Its owner.
        player: PlayerId,
        /// Its kind.
        kind: crate::stats::BuildingKind,
        /// Rounds now loaded.
        loaded: u8,
    },
    /// An autofilling drone bay bought its next drone.
    DroneAutofilled {
        /// The machine with the bay.
        unit: UnitId,
        /// Its owner, who paid.
        player: PlayerId,
        /// Scrap paid.
        cost: u32,
    },
    /// A drone bay finished building a drone.
    DroneAssembled {
        /// The machine with the bay.
        unit: UnitId,
        /// Its owner.
        player: PlayerId,
        /// Drones now docked.
        docked: u8,
    },
    /// A docked drone took off from its host.
    DroneLaunched {
        /// The host.
        host: UnitId,
        /// The drone, now in the world.
        drone: UnitId,
        /// Their owner.
        player: PlayerId,
    },
    /// A drone came home and docked, out of the world.
    DroneDocked {
        /// The host.
        host: UnitId,
        /// The drone, no longer in the world.
        drone: UnitId,
        /// Their owner.
        player: PlayerId,
    },
    /// A silo launched a warhead.
    WarheadLaunched {
        /// The new warhead.
        warhead: WarheadId,
        /// The silo.
        silo: BuildingId,
        /// The launching seat.
        player: PlayerId,
        /// Where it launched.
        from: Vec2Fx,
        /// Where it will land.
        to: Vec2Fx,
        /// The tick it lands on.
        arrival: Tick,
    },
    /// A battery spent an interceptor on a hostile warhead, which left the
    /// world without landing.
    WarheadIntercepted {
        /// The warhead stopped.
        warhead: WarheadId,
        /// The seat that launched it.
        player: PlayerId,
        /// The battery.
        battery: BuildingId,
        /// The battery's owner.
        battery_player: PlayerId,
        /// Which pod fired: the loaded count left after the shot.
        pod: u8,
        /// Where the warhead was stopped.
        at: Vec2Fx,
        /// Where it would have landed.
        impact: Vec2Fx,
    },
    /// A warhead reached its target and burst.
    WarheadLanded {
        /// The warhead.
        warhead: WarheadId,
        /// The seat that launched it.
        player: PlayerId,
        /// Impact point.
        at: Vec2Fx,
    },
    /// A cradle's last work finished: the cradle is gone and its
    /// experimental stands where it was.
    UnitAssembled {
        /// The cradle, no longer in the world.
        cradle: BuildingId,
        /// The machine that stood up.
        unit: UnitId,
        /// Its kind.
        kind: UnitKind,
        /// Its owner.
        player: PlayerId,
        /// Where it stands.
        pos: Vec2Fx,
    },
}

/// The source of an accepted unit repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum UnitRepairSource {
    /// A unit's field welder.
    FieldWelder {
        /// The welder doing the work.
        unit: UnitId,
    },
    /// A Repair Bay aura pulse.
    RepairBay {
        /// The Repair Bay supplying the pulse.
        building: BuildingId,
    },
    /// The machine's own kiln, fed one unit of wreck from this tile.
    Kiln {
        /// Where the wreck came from.
        tile: TilePos,
    },
}

/// Everything [`crate::State::tick`] has to say about one tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickReport {
    /// The tick that just ran (i.e. `state.tick` before the call).
    pub tick: Tick,
    /// Events in the order they occurred.
    pub events: Vec<Event>,
    /// Ground propulsion and forced displacement, observed before cleanup.
    #[serde(default)]
    pub movement: Vec<GroundMotion>,
}

/// Presentation-only decomposition of one ground body's displacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroundMotion {
    /// Body that moved; records are ordered by id.
    pub unit: UnitId,
    /// Displacement produced by the driving integrator.
    pub propulsion: Vec2Fx,
    /// Displacement imposed by overlap separation.
    pub correction: Vec2Fx,
}

/// Why an order program stalled. Every variant derives from the acting
/// player's own situation — pathing, funds, footing — never from
/// hidden enemy state, so the shell can voice any of these verbatim
/// without leaking intelligence through the fog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StallReason {
    /// The goal (or every doorstep of the work site) is out of reach. A
    /// walk ends on the reachable tile nearest its goal and its program
    /// continues, as does a scout leg whose goal no ground sees; a patrol
    /// lap passes silently. A worker's run to a drop-off advances its
    /// program as if finished, rotating in a patrol, and reports each time.
    /// Other orders drop only themselves, except a chase, which ends the
    /// whole program.
    NoRoute,
    /// No standable tile within weapon reach of the victim.
    NoFiringPosition,
    /// The bank ran dry mid-job.
    InsufficientScrap,
    /// The transport's sling is full; the boarder stands down where it
    /// stopped.
    TransportFull,
    /// No open ground within the unload scan around the drop point; the
    /// stranded cargo stays aboard.
    NoOpenGround,
    /// A scout is waiting for a safe way to see its goal. Reported
    /// periodically while the wait lasts; the order itself is kept.
    /// Own-state only: it names no threat. Workers never wait on danger.
    DangerHold,
    /// A scout stopped short of its goal, at the safest place it could
    /// reach that still sees it. A patrol lap passes silently.
    SafeVantage,
    /// A scout found no safe way to see its goal before its caution ran
    /// out and gave that leg up. A patrol lap passes silently.
    NoSafeVantage,
    /// A queued build reached a cradle whose crew was already full of
    /// workers at least as fast, so the worker moved on.
    CrewFull,
}
