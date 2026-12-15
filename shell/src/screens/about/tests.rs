use super::*;
use crate::tests::support::keystroke;
use aftermine_protocol::Key;

fn drive(screen: &mut AboutScreen, key: Key) -> Out {
    let mut sounds = Vec::new();
    screen.update(&keystroke(key), &mut sounds)
}

#[test]
fn shows_the_build_and_where_support_the_policy_and_licenses_live() {
    let build = BuildIdentity::new("0.1.0", "053c22fd9a1b2c3d4e5f60718293a4b5c6d7e8f9", "false");
    let screen = AboutScreen::open(&build);
    assert_eq!(
        screen.facts,
        [
            ("VERSION", "0.1.0 (053c22f)"),
            ("SUPPORT", "support@aftermine.app"),
            ("PRIVACY POLICY", "aftermine.app/privacy"),
            ("THIRD-PARTY LICENSES", "aftermine.app/licenses"),
        ]
        .map(|(label, value)| (label, value.to_string()))
    );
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
