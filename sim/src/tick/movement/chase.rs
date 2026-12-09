//! Chases: an attacker that follows a fleeing machine, firing on the move,
//! keeps pace with it once it is well inside its reach instead of running
//! it down. It drives no faster than the machine's apparent speed, so the
//! gap holds and the chase neither closes onto its victim nor stops and
//! starts at the edge of reach.
//!
//! Nothing here is stored. The caps are derived from orders, routes and
//! positions as movement begins, in unit order.

use crate::Target;
use crate::state::{Order, State, Unit};
use crate::stats::{Domain, RULES};
use crate::tick::fire::{Fire, Landing, ShotEnd, clear_line};
use chassis::fx::{Fx, Vec2Fx};

/// The motion `unit` is already showing: a ground motor's retained speed
/// along its heading, including pathless coasting, or a flyer's speed along
/// its current steering line.
pub(in crate::tick) fn apparent_velocity(unit: &Unit) -> Option<Vec2Fx> {
    if unit.kind.stats().domain == Domain::Ground {
        return (unit.drive_speed() > Fx::ZERO)
            .then(|| chassis::compass::dir(unit.heading) * unit.drive_speed());
    }
    let path = unit.path.as_ref()?;
    let next = path.waypoints.get(path.next as usize)?.center();
    let delta = next - unit.pos;
    let distance = delta.length();
    (distance > Fx::ZERO).then(|| delta * (unit.kind.stats().speed / distance))
}

/// Whether motion along `velocity` carries a body further along `away`.
pub(in crate::tick) fn moving_away(velocity: Vec2Fx, away: Vec2Fx) -> bool {
    velocity.x * away.x + velocity.y * away.y > Fx::ZERO
}

/// The speed each unit may drive at this tick to keep pace with the machine
/// it chases, by unit slot. `None` drives at its own top speed.
pub(super) fn caps(state: &State) -> Vec<Option<Fx>> {
    state.units.iter().map(|unit| cap(state, unit)).collect()
}

/// The pace of the victim `unit` follows on the move: one running away from
/// it with a clear shot between them, beyond its gun's dead zone and well
/// inside its reach. A retreat out of the dead zone and a route round a
/// blocked line keep their own speed.
fn cap(state: &State, unit: &Unit) -> Option<Fx> {
    let Order::Attack { target, .. } = unit.order else {
        return None;
    };
    unit.path.as_ref()?;
    let view = state.attack_view(unit.player, target)?;
    let Some(Target::Unit(victim)) = view.entity else {
        return None;
    };
    let victim = state.unit(victim)?;
    let velocity = apparent_velocity(victim)?;
    let weapon = unit
        .kind
        .stats()
        .weapons
        .iter()
        .find(|weapon| weapon.targets.covers(view.domain))?;
    if !super::super::brain::follows_on_the_move(unit.kind, weapon) {
        return None;
    }
    let aim = view.aim_from(unit.pos);
    if !moving_away(velocity, aim - unit.pos) {
        return None;
    }
    let reach = super::super::brain::unit_weapon_reach(state, unit.kind, view.entity, weapon);
    let hold = (reach - RULES.chase_hold).max(Fx::ZERO);
    let gap = unit.pos.dist_sq(aim);
    let follows = gap <= hold * hold
        && gap >= weapon.minimum_range * weapon.minimum_range
        && clear_line(
            state,
            Fire::of(weapon),
            ShotEnd::new(unit.pos, unit.domain()),
            ShotEnd::new(aim, view.domain).on(view.footing()),
            Landing::Checked,
        );
    follows.then(|| velocity.length())
}
