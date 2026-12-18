use super::*;
use crate::camera::Camera;

/// A camera holding still at about `zoom`.
fn camera(zoom: f32) -> Camera {
    let viewport = vec2(1280.0, 800.0);
    let mut camera = Camera::new(vec2(20.3, 11.7), 40, 24, viewport);
    camera.zoom_at(viewport * 0.5, (zoom / camera.zoom).log(1.15));
    camera.update(1.0);
    assert!(!camera.zooming());
    camera
}

/// A camera at about `zoom` with a glide just begun.
fn gliding(zoom: f32) -> Camera {
    let mut camera = camera(zoom);
    camera.zoom_at(vec2(333.0, 271.0), 1.0);
    camera.pan(vec2(0.137, 0.211));
    assert!(camera.zooming());
    camera
}

#[test]
fn a_gliding_view_stays_exact_and_a_still_one_lands_on_a_whole_pixel() {
    let moving = gliding(12.0);
    assert_eq!(
        GroundView::live(&moving).origin,
        moving.to_screen(Vec2::ZERO)
    );
    let still = GroundView::live(&camera(12.0));
    assert_eq!(still.origin, still.origin.round());
}

#[test]
fn the_raised_layer_reaches_past_the_map_by_the_terrace_margin() {
    let map = Map::parse(&["....".to_owned(), "....".to_owned()])
        .expect("rows parse")
        .0;
    assert_eq!(Layer::Floor.extent(&map), (Vec2::ZERO, vec2(4.0, 2.0)));
    let margin = Vec2::splat(terraces::MARGIN as f32);
    assert_eq!(
        Layer::Raised.extent(&map),
        (-margin, vec2(4.0, 2.0) + margin)
    );
}
