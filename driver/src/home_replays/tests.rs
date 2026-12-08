use super::*;
use aftermine_sim::{BuildingId, BuildingKind, PlayerId, UnitId, UnitKind, WarheadId};

fn clip() -> Clip {
    Clip::new(
        KEYFRAME_EVERY,
        Fight {
            center: (20, 12),
            opposed: 1,
        },
    )
}

fn at(x: i32, y: i32) -> Vec2Fx {
    TilePos::new(x, y).center()
}

fn fired(kind: UnitKind, from: Vec2Fx) -> Event {
    Event::AttackHit {
        attacker: UnitId(1),
        attacker_kind: kind,
        weapon: 0,
        target: None,
        attacker_pos: from,
        target_pos: from,
    }
}

fn died(kind: UnitKind, pos: Vec2Fx) -> Event {
    Event::UnitDied {
        unit: UnitId(1),
        kind,
        player: PlayerId(0),
        pos,
        grounded: true,
    }
}

fn landed(pos: Vec2Fx) -> Event {
    Event::WarheadLanded {
        warhead: WarheadId(1),
        player: PlayerId(0),
        at: pos,
    }
}

#[test]
fn only_what_the_view_holds_counts() {
    let mut clip = clip();
    let tick = clip.start;
    clip.note(tick, &died(UnitKind::Sentinel, at(25, 12)));
    clip.note(
        tick,
        &Event::BuildingDestroyed {
            building: BuildingId(1),
            kind: BuildingKind::Turret,
            player: PlayerId(1),
            tier: 0,
            pos: at(20, 12),
        },
    );
    clip.note(tick, &died(UnitKind::Sentinel, at(70, 40)));
    clip.note(tick, &fired(UnitKind::Roc, at(70, 40)));
    clip.note(tick, &landed(at(70, 40)));
    assert_eq!(
        clip.lost,
        u64::from(UnitKind::Sentinel.stats().cost)
            + u64::from(BuildingKind::Turret.invested_cost(0))
    );
    assert_eq!(clip.experimental_seconds, 0);
    assert_eq!(clip.warheads, 0);
}

#[test]
fn an_experimental_counts_each_second_it_fires() {
    let mut clip = clip();
    let second = u64::from(TICKS_PER_SECOND);
    clip.note(clip.start, &fired(UnitKind::Roc, at(20, 12)));
    clip.note(clip.start + 1, &fired(UnitKind::Roc, at(22, 12)));
    clip.note(clip.start + second, &fired(UnitKind::Maw, at(20, 14)));
    clip.note(
        clip.start + 2 * second,
        &fired(UnitKind::Sentinel, at(20, 12)),
    );
    assert_eq!(clip.experimental_seconds, 2);
}

#[test]
fn warheads_and_experimentals_outweigh_their_losses() {
    let mut clip = clip();
    let tick = clip.start;
    clip.note(
        tick,
        &Event::WarheadLaunched {
            warhead: WarheadId(1),
            silo: BuildingId(1),
            player: PlayerId(0),
            from: at(18, 10),
            to: at(60, 40),
            arrival: tick + 200,
        },
    );
    clip.note(
        tick,
        &Event::WarheadIntercepted {
            warhead: WarheadId(2),
            player: PlayerId(1),
            battery: BuildingId(2),
            battery_player: PlayerId(0),
            pod: 1,
            at: at(24, 14),
            impact: at(26, 14),
        },
    );
    clip.note(tick, &landed(at(20, 12)));
    clip.note(tick, &fired(UnitKind::Roc, at(20, 12)));
    assert_eq!(clip.warheads, 3);
    assert_eq!(clip.score(), EXPERIMENTAL_SECOND + 3 * WARHEAD);
}
