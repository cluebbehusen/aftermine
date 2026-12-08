//! The match's controller pointer: a reticle at the center of the screen.
//!
//! The reticle marks a spot on the ground, and the camera centers on that
//! spot as far as the map's edge allows; where the edge holds the camera
//! back, the reticle sits off center over the spot. The left stick moves
//! the spot, faster the further it is pushed, and the right stick zooms
//! about it. Because the spot is ground rather than a screen offset, a zoom,
//! a resized window or a jump never moves it. The reticle snaps onto what
//! the selection can act on near it, except while a structure is armed for
//! placement: a unit or structure, an enemy only for a selection that can
//! attack it, and a scrap node for one that can harvest. D-pad up, down and
//! left and a right-stick click jump the camera. Menus never see this: they
//! read pad buttons as menu keys.

pub(crate) use super::select::Picked;
use super::select::{Reach, pick, pick_where, scrap_near};
use super::{InputState, Pointer, dispatch_action};
use crate::action::{Action, BindingMap};
use crate::camera::Camera;
use crate::config::ReticleSnap;
use crate::game::{Game, Salvage, Scene};
use aftermine_protocol::PadButton;
use aftermine_sim::stats::Domain;
use chassis::grid::TilePos;
use macroquad::prelude::Vec2;

/// Logical pixels an off-center reticle keeps from the window's edge.
const EDGE_MARGIN: f32 = 32.0;
/// An offset under this many logical pixels is rounding: the reticle is
/// centered.
const CENTERED: f32 = 0.01;

/// How far around the reticle it snaps, and the share of stick speed left
/// while it rests on something, so a passing unit is easy to stop on. A
/// stick aims far less finely than a mouse; with snap off, the reticle
/// picks as a mouse does and never slows.
fn snap_feel(snap: ReticleSnap) -> (Reach, f32) {
    match snap {
        ReticleSnap::Off => (Reach::MOUSE, 1.0),
        ReticleSnap::Light => (Reach::around(12.0), 0.85),
        ReticleSnap::Standard => (Reach::around(18.0), 0.7),
        ReticleSnap::Strong => (Reach::around(24.0), 0.5),
    }
}

/// What the reticle rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Snap {
    /// A unit or structure.
    Entity(Picked),
    /// A scrap node's tile.
    Pile(TilePos),
}

impl Snap {
    /// Whether the player still sees what the reticle rests on.
    pub(crate) fn seen(self, game: &Scene<'_>) -> bool {
        match self {
            Self::Entity(picked) => picked.seen(game),
            Self::Pile(tile) => matches!(game.known_salvage(tile), Some(Salvage::Scrap(_))),
        }
    }
}

/// What the reticle at `screen` snaps onto within `reach`: the unit or
/// structure a press would pick, among those the selection can act on,
/// else the nearest scrap node while the selection can harvest. Battle
/// wreck never holds it.
pub(super) fn resolve(game: &Game, screen: Vec2, ui: f32, reach: Reach) -> Option<Snap> {
    let view = game.view();
    if let Some(picked) = pick_where(game, screen, ui, reach, |picked| acts_on(&view, picked)) {
        return Some(Snap::Entity(picked));
    }
    if !view.selection_has_worker() {
        return None;
    }
    let world = game.presentation.camera.to_world(screen);
    scrap_near(
        game,
        world,
        reach.structures_in_world(ui, game.presentation.camera.zoom),
    )
    .map(Snap::Pile)
}

/// What a press of A at `screen` names: what the reticle snaps onto there,
/// else whatever lies right under it, as a click would pick. Aimed straight
/// at an enemy the selection cannot attack, A still selects it to read.
pub(super) fn press_target(game: &Game, screen: Vec2, ui: f32, reach: Reach) -> Option<Snap> {
    resolve(game, screen, ui, reach)
        .or_else(|| pick(game, screen, ui, Reach::MOUSE).map(Snap::Entity))
}

/// Whether the selection can act on `picked`: anything but an enemy, and
/// an enemy too unless the selection holds own units of which none can
/// attack it.
fn acts_on(game: &Scene<'_>, picked: Picked) -> bool {
    let (owner, domain) = match picked {
        Picked::Unit(id, owner) => (
            owner,
            game.state
                .unit(id)
                .map_or(Domain::Ground, aftermine_sim::Unit::domain),
        ),
        Picked::Building(_, owner) => (owner, Domain::Ground),
    };
    !game.state.hostile(game.presentation.human, owner)
        || !game.selection_has_own(|_| true)
        || game.selection_attacks(domain)
}

/// What the reticle picks and snaps across under the player's snap
/// setting: a press at the reticle, an order's aim and a paint brush's
/// start all reach as far.
pub(super) fn reach(input: &InputState) -> Reach {
    snap_feel(input.pad_prefs.snap).0
}

/// Where the reticle sits and what it rests on.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Reticle {
    /// The ground the reticle marks while the map's edge holds the camera
    /// off it; none while the reticle sits at the camera's center.
    aim: Option<Vec2>,
    /// Where the camera stood when the reticle last settled. A camera that
    /// moved since, under another pointer, takes the reticle back to center.
    settled: Option<Vec2>,
    /// The reticle's screen point as it last settled.
    point: Vec2,
    /// What the reticle has snapped onto.
    snap: Option<Snap>,
}

impl Reticle {
    /// The reticle's screen point.
    pub(crate) fn point(&self) -> Vec2 {
        self.point
    }

    /// The ground the reticle marks.
    pub(crate) fn ground(&self, camera: &Camera) -> Vec2 {
        self.aim.unwrap_or(camera.center)
    }

    /// What the reticle has snapped onto.
    pub(crate) fn snap(&self) -> Option<Snap> {
        self.snap
    }

    /// Brings the camera to the marked ground as far as the map's edge
    /// allows, keeps the reticle inside the window, and places it over the
    /// ground.
    fn settle(&mut self, camera: &mut Camera, ui: f32) {
        let mut offset = Vec2::ZERO;
        if let Some(aim) = self.aim {
            camera.pan(aim - camera.center);
            let bound = (camera.viewport() * 0.5 - Vec2::splat(EDGE_MARGIN * ui)).max(Vec2::ZERO);
            offset = ((aim - camera.center) * camera.zoom).clamp(-bound, bound);
            self.aim = (offset.length() >= CENTERED).then(|| camera.center + offset / camera.zoom);
            if self.aim.is_none() {
                offset = Vec2::ZERO;
            }
        }
        self.point = camera.viewport() * 0.5 + offset;
        self.settled = Some(camera.center);
    }
}

/// Pans by the held sticks and keys, zooms by the right stick, then settles
/// what the reticle rests on. Runs every frame of a match: sticks send only
/// when they move. `keys` is the world travel the held pan keys ask for.
pub(super) fn update(game: &mut Game, input: &mut InputState, dt: f32, keys: Vec2) {
    let prefs = input.pad_prefs;
    let (reach, friction) = snap_feel(prefs.snap);
    // A paint sweep wants an even stroke, so nothing it passes slows it.
    let painting = super::paint::painting(input);
    // A structure goes on the ground under the reticle, never onto what it
    // rests on, so while one is armed nothing snaps or slows the reticle.
    let snaps = input.placing_kind().is_none();
    let ui = input.ui;
    let (left, right) = input.camera_sticks();
    // A stick held since a menu was up moves the camera too, so it makes
    // the pad the pointer even though the match never saw it move.
    if left != Vec2::ZERO || right != Vec2::ZERO {
        input.pad_points();
    }
    let pad = input.last_pointer == Pointer::Pad;
    let camera = &mut game.presentation.camera;
    let reticle = &mut input.reticle;
    if pad {
        // While the pad points, every pan moves the marked ground, and the
        // camera follows it as far as the map's edge allows.
        let mut travel = keys;
        if left != Vec2::ZERO {
            let friction = if snaps && reticle.snap.is_some() && !painting {
                friction
            } else {
                1.0
            };
            travel += crate::camera::controls::stick_travel(
                camera,
                left,
                prefs.stick_speed * friction,
                dt,
            );
        }
        if travel != Vec2::ZERO {
            reticle.aim = Some(reticle.ground(camera) + travel);
        }
    } else {
        camera.pan(keys);
        if reticle.settled != Some(camera.center) {
            reticle.aim = None;
        }
    }
    reticle.settle(camera, ui);
    if pad {
        crate::camera::controls::stick_zoom(
            camera,
            reticle.point,
            right.y,
            prefs.zoom_inverted,
            dt,
        );
    }
    input.reticle.snap = (pad && snaps)
        .then(|| {
            let point = input.reticle.point;
            (!super::click_on_hud(game, point))
                .then(|| resolve(game, point, ui, reach))
                .flatten()
        })
        .flatten();
}

/// A controller button pressed during a match. D-pad up, down and left
/// jump the camera as the matching keys do, and a right-stick click
/// centers on the selection; D-pad right belongs to [`super::pad_ring`].
pub(super) fn press(
    game: &mut Game,
    input: &mut InputState,
    bindings: &BindingMap,
    button: PadButton,
) {
    match button {
        PadButton::DpadUp => dispatch_action(game, input, bindings, Action::HomeCamera),
        PadButton::DpadDown => dispatch_action(game, input, bindings, Action::CycleIdleWorker),
        PadButton::DpadLeft => dispatch_action(game, input, bindings, Action::JumpToLastAlert),
        PadButton::RightStick => {
            if let Some(world) = selection_center(game) {
                look_at(game, input, world);
            }
        }
        _ => {}
    }
}

/// Jumps the camera to `world` and rests the reticle on it, off center
/// where the map's edge holds the camera back. Every camera jump in a
/// match goes through here.
pub(super) fn look_at(game: &mut Game, input: &mut InputState, world: Vec2) {
    let camera = &mut game.presentation.camera;
    let stroke = input
        .stroke_reached()
        .map(|(by, reached)| (by, camera.to_screen(reached)));
    camera.center = world;
    camera.pan(Vec2::ZERO); // re-clamp
    input.reticle.aim = Some(world);
    input.reticle.settle(camera, input.ui);
    // A jump crosses no ground, so a held stroke goes on from the reticle,
    // or from the same spot on the screen, never across the map.
    if let Some((by, screen)) = stroke {
        let from = match by {
            super::Presser::Pad(_) => input.reticle.ground(camera),
            _ => camera.to_world(screen),
        };
        input.restart_stroke_at(from);
    }
}

fn selection_center(game: &Game) -> Option<Vec2> {
    let selection = &game.presentation.selection;
    let members = if selection.units().is_empty() {
        super::Group::Buildings(selection.buildings().to_vec())
    } else {
        super::Group::Units(selection.units().to_vec())
    };
    members.center(&game.view())
}

#[cfg(test)]
mod tests;
