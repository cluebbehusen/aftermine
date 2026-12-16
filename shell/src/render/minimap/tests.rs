use super::*;
use crate::numeric;
use crate::tests::support::sandbox;

const VIEWPORT: Vec2 = vec2(1280.0, 800.0);

#[test]
fn minimap_keeps_map_aspect_and_fits_its_budget() {
    for (w, h) in [(40, 24), (26, 16), (44, 20), (48, 30), (256, 256)] {
        let rect = minimap_rect_scaled(w, h, VIEWPORT, 1.0);
        assert!(rect.w <= MINIMAP_MAX.x + 0.01 && rect.h <= MINIMAP_MAX.y + 0.01);
        let map_aspect = w as f32 / h as f32;
        assert!(
            (rect.w / rect.h - map_aspect).abs() < 0.01,
            "{w}x{h} squished to {}x{}",
            rect.w,
            rect.h
        );
    }
}

#[test]
fn minimap_hugs_the_bottom_right_at_any_ui_scale() {
    for s in [1.0, 2.0] {
        let rect = minimap_rect_scaled(40, 24, VIEWPORT, s);
        assert_eq!(rect.x + rect.w, VIEWPORT.x - 12.0 * s);
        assert_eq!(rect.y + rect.h, VIEWPORT.y - 12.0 * s);
    }
}

#[test]
fn minimap_clicks_map_back_to_world_tiles() {
    let (map_w, map_h) = (40, 24);
    let rect = minimap_rect_scaled(map_w, map_h, VIEWPORT, 1.0);
    let scale = rect.w / map_w as f32;
    // The pixel at a tile center's minimap position maps back to it.
    for tile in [(0, 0), (20, 12), (39, 23)] {
        let screen = vec2(
            rect.x + (tile.0 as f32 + 0.5) * scale,
            rect.y + (tile.1 as f32 + 0.5) * scale,
        );
        let world = minimap_world_in(rect, map_w, screen).unwrap();
        assert_eq!(
            (
                numeric::to_i32(world.x.floor()),
                numeric::to_i32(world.y.floor())
            ),
            tile
        );
    }
    assert!(map_h as f32 * scale <= rect.h + 0.01);
}

#[test]
fn clicks_off_the_minimap_are_not_world_clicks() {
    let rect = minimap_rect_scaled(40, 24, VIEWPORT, 1.0);
    assert!(minimap_world_in(rect, 40, vec2(rect.x - 1.0, rect.y)).is_none());
    assert!(minimap_world_in(rect, 40, vec2(0.0, 0.0)).is_none());
}

#[test]
fn repainting_a_pixel_its_own_color_changes_nothing() {
    let mut image = Image::gen_image_color(3, 2, MINI_VOID);
    assert!(!repaint(&mut image, 2, 1, MINI_VOID));
    assert!(repaint(&mut image, 2, 1, MINI_ROCK));
    assert_eq!(image.get_pixel(2, 1), MINI_ROCK);
    assert_eq!(image.get_pixel(1, 1), MINI_VOID);
    assert!(!repaint(&mut image, 2, 1, MINI_ROCK));
}

#[test]
fn the_minimap_repaints_only_when_its_picture_can_change() {
    const STRAY: Color = color_u8!(255, 0, 255, 255);
    let mut game = crate::game::Game::with_viewport(aftermine_sim::Scenario::skirmish(), VIEWPORT)
        .expect("embedded skirmish builds");
    let mut paint = MinimapPaint::new(&game.view());
    assert!(paint.refresh(&game.view()), "the first refresh paints");
    let mut stray_survives = |game: &crate::game::Game| {
        paint.image.set_pixel(0, 0, STRAY);
        let changed = paint.refresh(&game.view());
        (changed, paint.image.get_pixel(0, 0) == STRAY)
    };

    assert_eq!(
        stray_survives(&game),
        (false, true),
        "same tick, same picture"
    );
    game.do_tick();
    assert_eq!(stray_survives(&game), (true, false), "a tick landed");
    game.update_fx(0.1);
    assert_eq!(
        stray_survives(&game),
        (false, true),
        "fade still on its step"
    );
    game.update_fx(0.2);
    assert_eq!(stray_survives(&game), (true, false), "fade took a step");
    game.presentation.overlay = true;
    assert_eq!(stray_survives(&game), (true, false), "the overlay sees all");
}

#[test]
fn unverified_sites_fill_the_minimap_as_the_world_draws_them() {
    let harvester = aftermine_sim::UnitKind::Harvester;
    let mut scenario = sandbox(
        48,
        10,
        2,
        &[(0, harvester, 40, 2), (1, harvester, 40, 7)],
        &[],
    );
    for player in &mut scenario.players {
        player.scrap = 1000;
        player.team = Some(0);
    }
    let mut game = crate::game::Game::with_viewport(scenario, VIEWPORT).expect("builds");
    let workers: Vec<_> = game.state.units().iter().map(|unit| unit.id).collect();
    let anchors = [
        chassis::grid::TilePos::new(40, 1),
        chassis::grid::TilePos::new(40, 6),
    ];
    // Blueprints go down only on ground their seat remembers but no longer
    // sees, so walk both workers out of sight of where they started.
    for (seat, worker) in workers.iter().enumerate() {
        game.pending.push(aftermine_sim::PlayerCommand {
            player: aftermine_sim::PlayerId::from_index(seat),
            command: aftermine_sim::Command::Advance {
                units: vec![*worker],
                goal: chassis::grid::TilePos::new(2, anchors[seat].y + 1),
                queue: false,
            },
        });
    }
    let fogged = |game: &crate::game::Game| {
        anchors.iter().all(|anchor| {
            (0..2).all(|seat| {
                let vision = game.state.vision(aftermine_sim::PlayerId::from_index(seat));
                (0..3).all(|dy| (0..3).all(|dx| !vision.visible(anchor.offset(dx, dy))))
            })
        })
    };
    for _ in 0..2000 {
        if fogged(&game) {
            break;
        }
        game.do_tick();
    }
    assert!(fogged(&game), "premise: both workers walked away");
    for (seat, worker) in workers.iter().enumerate() {
        game.pending.push(aftermine_sim::PlayerCommand {
            player: aftermine_sim::PlayerId::from_index(seat),
            command: aftermine_sim::Command::Build {
                units: vec![*worker],
                kind: aftermine_sim::BuildingKind::Fabricator,
                anchor: anchors[seat],
                queue: false,
                defer: true,
            },
        });
    }
    game.do_tick();
    let site = |seat: usize| {
        game.state
            .buildings()
            .iter()
            .find(|building| building.player == aftermine_sim::PlayerId::from_index(seat))
            .cloned()
            .expect("a blueprint per seat")
    };
    let (own, ally) = (site(0), site(1));
    assert!(own.provisional() && ally.provisional(), "premise");
    for overlay in [false, true] {
        game.presentation.overlay = overlay;
        let view = game.view();
        assert_eq!(
            structure_fill(&view, &own),
            Some(crate::render::entities::UNVERIFIED_SITE),
            "your own blueprint reads as unverified (overlay {overlay})"
        );
        assert_eq!(
            structure_fill(&view, &ally),
            None,
            "an ally's blueprint draws nowhere (overlay {overlay})"
        );
    }
}

#[test]
fn a_touch_only_minimap_clears_the_rounded_corner() {
    for viewport in [VIEWPORT, vec2(1158.0, 756.0), vec2(1376.0, 1032.0)] {
        for s in [0.75, 1.0, 1.5] {
            for (w, h) in [(40, 24), (26, 16), (48, 30)] {
                let desktop = minimap_rect_in(w, h, viewport, s, false);
                assert_eq!(desktop.right(), viewport.x - 12.0 * s);
                let touch = minimap_rect_in(w, h, viewport, s, true);
                assert_eq!((touch.w, touch.h), (desktop.w, desktop.h));
                assert!(
                    crate::tests::support::clears_rounded_corners(touch, viewport),
                    "{viewport} at {s} for {w}x{h}"
                );
            }
        }
    }
}
