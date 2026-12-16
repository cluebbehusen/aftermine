use super::*;
use crate::tests::support::{click, keystroke, tap};
use aftermine_protocol::{Key, MouseButton};
use macroquad::prelude::vec2;

fn drive(screen: &mut AboutScreen, key: Key) -> Out {
    let mut sounds = Vec::new();
    screen.update(&keystroke(key), &mut sounds)
}

fn press(screen: &mut AboutScreen, events: &[RawEvent]) -> Out {
    let mut sounds = Vec::new();
    screen.update(events, &mut sounds)
}

/// The middle of the zone that opens fact `index`'s link.
fn link_at(screen: &AboutScreen, index: usize) -> Vec2 {
    let zones = screen.link_zones(crate::render::viewport(), crate::render::ui_scale());
    zones.iter().find(|(i, _)| *i == index).unwrap().1.center()
}

#[test]
fn shows_the_build_and_where_support_the_policy_and_licenses_live() {
    let build = BuildIdentity::new("0.1.0", "053c22fd9a1b2c3d4e5f60718293a4b5c6d7e8f9", "false");
    let screen = AboutScreen::with_links(&build, true);
    let shown = screen.facts.map(|fact| (fact.label, fact.value, fact.link));
    assert_eq!(
        shown,
        [
            ("VERSION", "0.1.0 (053c22f)".to_string(), None),
            ("SUPPORT", "support@aftermine.app".to_string(), None),
            (
                "PRIVACY POLICY",
                "aftermine.app/privacy".to_string(),
                Some("https://aftermine.app/privacy")
            ),
            (
                "THIRD-PARTY LICENSES",
                "aftermine.app/licenses".to_string(),
                Some("https://aftermine.app/licenses")
            ),
        ]
    );
}

#[test]
fn without_a_browser_every_address_is_text() {
    let screen = AboutScreen::with_links(&BuildIdentity::default(), false);
    assert!(screen.facts.iter().all(|fact| fact.link.is_none()));
    let view = crate::render::viewport();
    assert!(screen.link_zones(view, 1.0).is_empty());
    let mut screen = screen;
    let middle = vec2(view.x / 2.0, view.y / 2.0);
    for y in [0.25, 0.5, 0.75].map(|f| view.y * f) {
        assert_eq!(press(&mut screen, &click(vec2(middle.x, y))), Out::Stay);
    }
}

#[test]
fn a_click_or_tap_on_a_link_opens_its_page() {
    let mut screen = AboutScreen::with_links(&BuildIdentity::default(), true);
    let privacy = link_at(&screen, 2);
    let licenses = link_at(&screen, 3);
    assert_eq!(
        press(&mut screen, &click(privacy)),
        Out::Open("https://aftermine.app/privacy")
    );
    assert_eq!(
        press(&mut screen, &tap(7, licenses)),
        Out::Open("https://aftermine.app/licenses")
    );
}

#[test]
fn a_press_dragged_off_a_link_opens_nothing() {
    let mut screen = AboutScreen::with_links(&BuildIdentity::default(), true);
    let privacy = link_at(&screen, 2);
    let away = vec2(privacy.x, privacy.y + 200.0);
    let events = [
        RawEvent::MouseDown {
            button: MouseButton::Left,
            x: privacy.x,
            y: privacy.y,
        },
        RawEvent::MouseUp {
            button: MouseButton::Left,
            x: away.x,
            y: away.y,
        },
    ];
    assert_eq!(press(&mut screen, &events), Out::Stay);
}

#[test]
fn link_zones_sit_on_their_values_a_fingertip_tall_without_overlapping() {
    let screen = AboutScreen::with_links(&BuildIdentity::default(), true);
    for (view, s) in [
        (vec2(1280.0, 800.0), 1.0),
        (vec2(1376.0, 1032.0), 1.0),
        (vec2(900.0, 600.0), 1.5),
    ] {
        let layout = Layout::of(view, s);
        let zones = screen.link_zones(view, s);
        assert_eq!(zones.iter().map(|z| z.0).collect::<Vec<_>>(), [2, 3]);
        for (index, zone) in &zones {
            let baseline = layout.values[*index];
            assert!(zone.h >= crate::theme::MIN_TOUCH_TARGET * s);
            assert!(zone.y < baseline && baseline - layout.value_size < zone.y + zone.h);
            assert!(zone.x >= 0.0 && zone.x + zone.w <= view.x);
            assert!(
                zone.y + zone.h
                    < layout
                        .labels
                        .get(index + 1)
                        .copied()
                        .unwrap_or(layout.credit)
            );
        }
        assert!(zones[0].1.y + zones[0].1.h <= zones[1].1.y);
    }
}

#[test]
fn the_version_marks_a_dirty_build_and_omits_an_unknown_commit() {
    let dirty = BuildIdentity::new("0.1.0", "053c22fd9a1b2c3d", "true");
    assert_eq!(version(&dirty), "0.1.0 (053c22f-dirty)");
    let archive = BuildIdentity::new("0.1.0", "unknown", "unknown");
    assert_eq!(version(&archive), "0.1.0");
}

#[test]
fn only_escape_leaves() {
    let mut screen = AboutScreen::open(&BuildIdentity::default());
    assert_eq!(drive(&mut screen, Key::Down), Out::Stay);
    assert_eq!(drive(&mut screen, Key::Enter), Out::Stay);
    assert_eq!(drive(&mut screen, Key::Escape), Out::Leave);
}
