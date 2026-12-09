use super::*;
use crate::state::PathFollow;
use crate::{PlayerId, Scenario, UnitKind};
use chassis::grid::TilePos;

/// The bodies as they stand now, as the brain phase indexes them.
fn indexed(state: &State) -> UnitIndex {
    let mut index = UnitIndex::new();
    index.rebuild(state.units());
    index
}

#[test]
fn allied_arrivals_claim_positions_with_full_cross_owner_spacing() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    state.players[1].team = state.players[0].team;
    let point = TilePos::new(15, 8).center();
    let id = state.spawn_unit(PlayerId(0), UnitKind::Harvester, point);
    let ally = state.spawn_unit(
        PlayerId(1),
        UnitKind::Harvester,
        point - Vec2Fx::new(Fx::lit("0.5"), Fx::ZERO),
    );
    state.unit_mut(ally).unwrap().path = Some(PathFollow {
        goal: TilePos::new(15, 8),
        final_point: Some(point),
        waypoints: vec![TilePos::new(15, 8)],
        next: 0,
        clearing: false,
    });
    assert!(claimed(
        &state,
        &indexed(&state),
        (id, Post::Contact),
        point,
        false
    ));
    assert!(
        !claimed(&state, &indexed(&state), (id, Post::Contact), point, true),
        "the nearer body keeps a contested position"
    );
    state.unit_mut(id).unwrap().path = state.unit(ally).unwrap().path.clone();
    assert!(claimed(
        &state,
        &indexed(&state),
        (ally, Post::Contact),
        point,
        true
    ));
    assert_eq!(
        Pressure::new(
            &state,
            &indexed(&state),
            (id, Post::Contact),
            point,
            Fx::ZERO
        )
        .neighbors[0]
            .spacing,
        UnitKind::Harvester.stats().radius * 2
    );
    state.players[1].team = state.players[0].team.wrapping_add(1);
    assert!(!claimed(
        &state,
        &indexed(&state),
        (id, Post::Contact),
        point,
        false
    ));
}

/// Two workers of one seat and one of an allied seat converge on one
/// position. Ranking by id within a seat but yielding across seats would
/// let each defer to the next in a cycle so none of them ever took it.
#[test]
fn exactly_the_nearest_of_mixed_allied_arrivals_keeps_a_position() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    state.players[1].team = state.players[0].team;
    let point = TilePos::new(15, 8).center();
    let offset = |distance: &str| point - Vec2Fx::new(Fx::lit(distance), Fx::ZERO);
    let farthest = state.spawn_unit(PlayerId(0), UnitKind::Harvester, offset("1.0"));
    let nearest = state.spawn_unit(PlayerId(0), UnitKind::Harvester, offset("0.3"));
    let middle = state.spawn_unit(
        PlayerId(1),
        UnitKind::Harvester,
        point + Vec2Fx::new(Fx::lit("0.6"), Fx::ZERO),
    );
    for id in [farthest, nearest, middle] {
        state.unit_mut(id).unwrap().path = Some(PathFollow {
            goal: TilePos::new(15, 8),
            final_point: Some(point),
            waypoints: vec![TilePos::new(15, 8)],
            next: 0,
            clearing: false,
        });
    }
    let keeps: Vec<_> = [farthest, nearest, middle]
        .into_iter()
        .filter(|&id| !claimed(&state, &indexed(&state), (id, Post::Contact), point, true))
        .collect();
    assert_eq!(keeps, [nearest]);
}

#[test]
fn a_destination_claims_its_point_from_across_the_arrival_window() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    let point = TilePos::new(15, 8).center();
    let id = state.spawn_unit(PlayerId(0), UnitKind::Harvester, point);
    let arriving = state.spawn_unit(
        PlayerId(0),
        UnitKind::Harvester,
        point + Vec2Fx::new(Fx::lit("1.2"), Fx::ZERO),
    );
    state.unit_mut(arriving).unwrap().path = Some(PathFollow {
        goal: TilePos::new(15, 8),
        final_point: Some(point),
        waypoints: vec![TilePos::new(15, 8)],
        next: 0,
        clearing: false,
    });
    assert!(claimed(
        &state,
        &indexed(&state),
        (id, Post::Contact),
        point,
        false
    ));
}

/// Two workers bound for overlapping positions after their paths
/// crossed: each stands nearer the other's position. Ranking each claim
/// by its own position keeps exactly one of them.
#[test]
fn crossed_arrivals_to_overlapping_positions_keep_exactly_one() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    let mine = TilePos::new(15, 8).center();
    let theirs = mine + Vec2Fx::new(Fx::lit("0.3"), Fx::ZERO);
    let farther = state.spawn_unit(
        PlayerId(0),
        UnitKind::Harvester,
        mine + Vec2Fx::new(Fx::lit("0.5"), Fx::ZERO),
    );
    let nearer = state.spawn_unit(
        PlayerId(0),
        UnitKind::Harvester,
        mine - Vec2Fx::new(Fx::lit("0.1"), Fx::ZERO),
    );
    for (id, point) in [(farther, mine), (nearer, theirs)] {
        state.unit_mut(id).unwrap().path = Some(PathFollow {
            goal: TilePos::containing(point),
            final_point: Some(point),
            waypoints: vec![TilePos::containing(point)],
            next: 0,
            clearing: false,
        });
    }
    assert!(claimed(
        &state,
        &indexed(&state),
        (farther, Post::Contact),
        mine,
        true
    ));
    assert!(!claimed(
        &state,
        &indexed(&state),
        (nearer, Post::Contact),
        theirs,
        true
    ));
}

#[test]
fn same_owner_precedence_is_unchanged_by_enemy_id_interleaving() {
    for enemy_count in [0, 7] {
        let mut state = Scenario::skirmish().build().unwrap();
        state.units.clear();
        let point = TilePos::new(15, 8).center();
        let first = state.spawn_unit(PlayerId(0), UnitKind::Harvester, point);
        for _ in 0..enemy_count {
            state.spawn_unit(
                PlayerId(1),
                UnitKind::Harvester,
                TilePos::new(20, 8).center(),
            );
        }
        let second = state.spawn_unit(PlayerId(0), UnitKind::Harvester, point);
        for id in [first, second] {
            state.unit_mut(id).unwrap().path = Some(PathFollow {
                goal: TilePos::new(15, 8),
                final_point: Some(point),
                waypoints: vec![TilePos::new(15, 8)],
                next: 0,
                clearing: false,
            });
        }
        assert!(!claimed(
            &state,
            &indexed(&state),
            (first, Post::Contact),
            point,
            true
        ));
        assert!(claimed(
            &state,
            &indexed(&state),
            (second, Post::Contact),
            point,
            true
        ));
    }
}

#[test]
fn only_nearby_arrivals_claim_a_position_across_body_sizes() {
    for kind in [
        UnitKind::Scuttler,
        UnitKind::Harvester,
        UnitKind::Excavator,
        UnitKind::Breaker,
        UnitKind::Buzzard,
    ] {
        let mut state = Scenario::skirmish().build().unwrap();
        state.units.clear();
        let point = TilePos::new(15, 8).center();
        let id = state.spawn_unit(PlayerId(0), kind, TilePos::new(9, 8).center());
        let other = state.spawn_unit(PlayerId(0), kind, TilePos::new(8, 8).center());
        state.unit_mut(other).unwrap().path = Some(PathFollow {
            goal: TilePos::new(15, 8),
            final_point: Some(point),
            waypoints: vec![TilePos::new(15, 8)],
            next: 0,
            clearing: false,
        });
        assert!(
            !claimed(&state, &indexed(&state), (id, Post::Contact), point, false),
            "distant {kind:?} reserved the destination"
        );
        state.unit_mut(other).unwrap().pos = point - Vec2Fx::new(Fx::lit("0.5"), Fx::ZERO);
        assert!(
            claimed(&state, &indexed(&state), (id, Post::Contact), point, false),
            "nearby {kind:?} lost its arrival claim"
        );
        state.unit_mut(other).unwrap().path = None;
        assert!(
            !claimed(&state, &indexed(&state), (id, Post::Contact), point, true),
            "idle traffic cancelled an admitted route"
        );
    }
}

#[test]
fn chooser_finds_a_farther_reachable_position_after_four_sealed_candidates() {
    let scenario: Scenario = serde_json::from_value(serde_json::json!({
        "name":"split firing positions", "mode":"sandbox", "map":vec![".......^........";12],
        "players":[{"name":"Local","scrap":0,"bot":false}],
        "units":[{"player":0,"kind":"sentinel","x":3,"y":5}]
    }))
    .unwrap();
    let state = scenario.build().unwrap();
    let id = state.units()[0].id;
    let goals = [(9, 3), (9, 4), (9, 5), (9, 6), (4, 5)].map(|(x, y)| TilePos::new(x, y));
    let candidates = goals
        .into_iter()
        .map(|goal| Position {
            goal,
            point: goal.center(),
        })
        .collect();
    let mut searches = 0;
    let path = choose(
        &state,
        &indexed(&state),
        (id, Post::Ranged),
        candidates,
        TilePos::new(10, 5).center(),
        |tile| state.passable(tile),
        |goal| {
            searches += 1;
            crate::tick::route_for(&state, UnitKind::Sentinel, TilePos::new(3, 5), goal)
        },
    )
    .unwrap();
    assert_eq!(path.goal, goals[4]);
    assert_eq!(searches, 5);
}

#[test]
fn chooser_prefers_free_space_and_still_accepts_an_occupied_fallback() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    let busy = TilePos::new(15, 8).center();
    let free = TilePos::new(15, 10).center();
    let id = state.spawn_unit(
        PlayerId(0),
        UnitKind::Scuttler,
        TilePos::new(10, 8).center(),
    );
    state.spawn_unit(PlayerId(0), UnitKind::Scuttler, busy);
    let position = |point| Position {
        goal: TilePos::containing(point),
        point,
    };
    let path = choose(
        &state,
        &indexed(&state),
        (id, Post::Contact),
        vec![position(busy), position(free)],
        TilePos::new(17, 8).center(),
        |_| true,
        |goal| Some(vec![goal]),
    )
    .unwrap();
    assert_eq!(path.final_point, Some(free));
    let path = choose(
        &state,
        &indexed(&state),
        (id, Post::Contact),
        vec![position(busy)],
        TilePos::new(17, 8).center(),
        |_| true,
        |goal| Some(vec![goal]),
    )
    .unwrap();
    assert_eq!(path.final_point, Some(busy));
}

/// Narrowing the neighbors to a query area must never change a rank
/// inside it.
#[test]
fn pressure_ranks_ignore_only_neighbors_beyond_reach() {
    let mut state = Scenario::skirmish().build().expect("skirmish builds");
    for _ in 0..120 {
        state.tick(&[]);
    }
    let everywhere = Fx::from_num(4096);
    let mut claims = 0;
    for unit in state.units().iter().filter(|unit| unit.hp > 0) {
        for (reach, post) in [Fx::ZERO, Fx::lit("1.5"), Fx::from_num(3)]
            .into_iter()
            .flat_map(|reach| [(reach, Post::Contact), (reach, Post::Ranged)])
        {
            let center = unit.pos;
            let asker = (unit.id, post);
            let near = Pressure::new(&state, &indexed(&state), asker, center, reach);
            let all = Pressure::new(&state, &indexed(&state), asker, center, everywhere);
            for dy in -4..=4 {
                for dx in -4..=4 {
                    let offset =
                        Vec2Fx::new(Fx::from_num(dx), Fx::from_num(dy)) * (reach / Fx::from_num(4));
                    if offset.length() > reach {
                        continue;
                    }
                    let point = center + offset;
                    for retained in [false, true] {
                        let rank = near.rank(point, retained);
                        assert_eq!(rank, all.rank(point, retained), "{:?}", unit.id);
                        claims += usize::from(rank != (0, 0, 0));
                    }
                }
            }
        }
    }
    assert!(claims > 0, "no neighbor ever pressed a probe");
}

/// What [`Pressure::new`] keeps of a neighbor, comparably.
type Kept = (UnitId, Option<Vec2Fx>, Fx, Option<Post>, Option<bool>);

/// Sorted by unit: the order of the neighbors never matters.
fn kept(pressure: &Pressure, state: &State) -> Vec<Kept> {
    let mut kept: Vec<Kept> = pressure
        .neighbors
        .iter()
        .map(|n| {
            let id = state
                .units()
                .iter()
                .find(|u| u.pos == n.pos)
                .expect("a neighbor stands where a unit does")
                .id;
            (id, n.destination, n.spacing, n.post, n.earlier)
        })
        .collect();
    kept.sort_unstable_by_key(|kept| kept.0);
    kept
}

/// The neighbors a walk over every unit keeps, as `Pressure::new` kept
/// them before it walked a window of the unit index.
fn scanned(state: &State, (id, post): (UnitId, Post), center: Vec2Fx, reach: Fx) -> Vec<Kept> {
    let unit = state.unit(id).expect("position owner");
    state
        .units()
        .iter()
        .filter(|other| {
            other.id != id
                && other.hp > 0
                && !state.hostile(other.player, unit.player)
                && other.domain() == unit.domain()
        })
        .filter(|other| {
            let bound = reach
                + unit.kind.stats().radius
                + other.kind.stats().radius
                + crate::stats::RULES.arrival_window
                + const { Fx::lit("0.0625") };
            other.pos.dist_sq(center) < bound * bound
        })
        .map(|other| {
            let destination = other
                .path
                .as_ref()
                .map(|path| path.final_point.unwrap_or(path.goal.center()))
                .filter(|&point| {
                    other.pos.dist_sq(point)
                        <= crate::stats::RULES.arrival_window * crate::stats::RULES.arrival_window
                });
            let other_post = super::post(state, other);
            (
                other.id,
                destination,
                spacing((unit, Some(post)), (other, other_post)),
                other_post,
                (other.player == unit.player).then_some(other.id < id),
            )
        })
        .collect()
}

#[test]
fn indexed_pressure_keeps_exactly_the_neighbors_a_walk_over_every_unit_keeps() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    state.players[1].team = state.players[0].team;
    let kinds = [
        UnitKind::Harvester,
        UnitKind::Sentinel,
        UnitKind::Maw,
        UnitKind::Excavator,
        UnitKind::Kestrel,
        UnitKind::Roc,
    ];
    let mut rng = chassis::rng::Pcg32::new(7, 3);
    let mut coordinate = |low: i32, span: u32| {
        Fx::from_num(low) + Fx::from_bits(i64::from(rng.next_below(span << 16)) << 16)
    };
    let mut placed = Vec::new();
    for i in 0..60 {
        let pos = Vec2Fx::new(coordinate(8, 14), coordinate(3, 10));
        placed.push((pos, kinds[i % kinds.len()], PlayerId::from_index(i % 3 % 2)));
    }
    for (i, &(pos, kind, player)) in placed.iter().enumerate() {
        let id = state.spawn_unit(player, kind, pos);
        if i % 4 == 0 {
            let goal = TilePos::containing(pos).offset(1, 0);
            state.unit_mut(id).unwrap().path = Some(PathFollow {
                goal,
                final_point: Some(pos + Vec2Fx::new(Fx::lit("0.9"), Fx::lit("0.3"))),
                waypoints: vec![goal],
                next: 0,
                clearing: false,
            });
        }
    }
    state.players[1].team = state.players[0].team.wrapping_add(1);
    let index = indexed(&state);
    let mut compared = 0;
    for unit in state.units() {
        for reach in [Fx::ZERO, Fx::lit("1.5"), Fx::lit("4.25")] {
            for ((dx, dy), post) in [(0, 0), (3, -2), (-5, 1), (2, 6)]
                .into_iter()
                .zip([Post::Contact, Post::Ranged].into_iter().cycle())
            {
                let center = unit.pos + Vec2Fx::new(Fx::from_num(dx) / 2, Fx::from_num(dy) / 2);
                let pressure = Pressure::new(&state, &index, (unit.id, post), center, reach);
                let reference = scanned(&state, (unit.id, post), center, reach);
                assert_eq!(
                    kept(&pressure, &state),
                    reference,
                    "{:?} at {center:?}",
                    unit.id
                );
                compared += reference.len();
            }
        }
    }
    assert!(compared > 1000, "too few neighbors compared: {compared}");
}

/// Lazy admission must choose what the chooser picks among the admitted
/// candidates alone, searching the same routes in the same order, while
/// asking about fewer candidates when the first admitted one is free.
#[test]
fn lazily_admitted_choices_match_choices_among_admitted_candidates() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    let site = state.place_site(
        PlayerId(0),
        crate::stats::BuildingKind::Fabricator,
        TilePos::new(15, 7),
    );
    let asker = state.spawn_unit(
        PlayerId(0),
        UnitKind::Harvester,
        TilePos::new(10, 8).center(),
    );
    state.unit_mut(asker).unwrap().order = crate::Order::Build { site };
    let b = state.building(site).unwrap().clone();
    let unit = state.unit(asker).unwrap().clone();
    let clearance = crate::tick::brain::contact::clearance(&unit);
    let surface = state.work_surface(&unit, &b);
    let positions: Vec<Position> = crate::geometry::work_positions(
        b.anchor,
        b.kind.size(),
        clearance,
        unit.kind.stats().radius * crate::stats::RULES.contact_compression,
    )
    .into_iter()
    .map(|entry| Position {
        goal: crate::geometry::work_tile(entry, unit.pos, b.center()),
        point: surface.stance(entry, clearance),
    })
    .collect();
    for position in &positions[..3] {
        let builder = state.spawn_unit(PlayerId(0), UnitKind::Harvester, position.point);
        state.unit_mut(builder).unwrap().order = crate::Order::Build { site };
    }
    let index = indexed(&state);
    let center = b.center();
    let slot = |p: &Position| {
        positions
            .iter()
            .position(|q| q.goal == p.goal && q.point == p.point)
            .expect("a listed position")
    };
    let route = |goal: TilePos| (goal.x + goal.y % 3 != 17).then(|| vec![goal]);
    let mut rng = chassis::rng::Pcg32::new(11, 5);
    let mut masks = vec![0, 0b1, 0b1010_1010, !0b111, !0, !0 >> 30];
    masks.extend((0..40).map(|_| rng.next_u64()));
    let mut waited = 0;
    for mask in masks {
        let admit = |p: &Position| mask >> slot(p) & 1 == 0;
        let mut eager_routes = Vec::new();
        let eager = choose(
            &state,
            &index,
            (asker, Post::Contact),
            positions.iter().copied().filter(admit).collect(),
            center,
            |tile| state.passable(tile),
            |goal| {
                eager_routes.push(goal);
                route(goal)
            },
        );
        let mut lazy_routes = Vec::new();
        let asked = std::cell::Cell::new(0);
        let lazy = choose_admitted(
            &state,
            &index,
            (asker, Post::Contact),
            positions.clone(),
            center,
            |tile| state.passable(tile),
            |p| {
                asked.set(asked.get() + 1);
                admit(p)
            },
            |goal| {
                lazy_routes.push(goal);
                route(goal)
            },
        );
        assert_eq!(lazy, eager, "mask {mask:#x}");
        assert_eq!(lazy_routes, eager_routes, "mask {mask:#x}");
        waited += usize::from(
            lazy.as_ref()
                .is_some_and(|path| !positions.iter().any(|p| Some(p.point) == path.final_point)),
        );
        if mask == 0 {
            assert!(asked.get() < positions.len() / 2, "asked {}", asked.get());
        }
    }
    assert!(waited > 0, "no choice fell back to a waiting position");
}

#[test]
fn bodies_pack_only_beside_contact_and_never_beside_ranged_fire() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    let spawn = |state: &mut State, player, x| {
        state.spawn_unit(
            PlayerId(player),
            UnitKind::Sentinel,
            TilePos::new(x, 8).center(),
        )
    };
    let ids = [
        spawn(&mut state, 0, 10),
        spawn(&mut state, 0, 12),
        spawn(&mut state, 1, 14),
    ];
    let [a, b, foe] = ids.map(|id| state.unit(id).unwrap());
    let full = UnitKind::Sentinel.stats().radius * 2;
    let packed = full * crate::stats::RULES.contact_compression;
    let (contact, ranged) = (Some(Post::Contact), Some(Post::Ranged));
    for (a_post, b_post, expected) in [
        (None, None, full),
        (contact, None, packed),
        (None, contact, packed),
        (contact, contact, packed),
        (ranged, None, full),
        (None, ranged, full),
        (ranged, contact, full),
        (contact, ranged, full),
        (ranged, ranged, full),
    ] {
        assert_eq!(
            spacing((a, a_post), (b, b_post)),
            expected,
            "{a_post:?} beside {b_post:?}"
        );
        assert_eq!(
            spacing((a, a_post), (foe, b_post)),
            full,
            "{a_post:?} beside a hostile {b_post:?}"
        );
    }
}

/// A ranged shooter claims a position clear of an idle crewmate's whole
/// body, where a unit in contact would pack beside it.
#[test]
fn shooters_claim_clear_of_idle_crewmates_that_contact_packs_beside() {
    let mut state = Scenario::skirmish().build().unwrap();
    state.units.clear();
    let point = TilePos::new(15, 8).center();
    let id = state.spawn_unit(
        PlayerId(0),
        UnitKind::Sentinel,
        TilePos::new(10, 8).center(),
    );
    state.spawn_unit(
        PlayerId(0),
        UnitKind::Sentinel,
        point + Vec2Fx::new(Fx::lit("0.5"), Fx::ZERO),
    );
    let index = indexed(&state);
    let neighbor = |post| {
        let pressure = Pressure::new(&state, &index, (id, post), point, Fx::ZERO);
        assert_eq!(pressure.neighbors.len(), 1);
        pressure.neighbors[0].spacing
    };
    let full = UnitKind::Sentinel.stats().radius * 2;
    assert_eq!(neighbor(Post::Ranged), full);
    assert_eq!(
        neighbor(Post::Contact),
        full * crate::stats::RULES.contact_compression
    );
}
