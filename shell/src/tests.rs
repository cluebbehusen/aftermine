use super::*;

pub(crate) mod support;

#[test]
fn the_touch_build_argv_parses_to_ordinary_defaults() {
    let args = Args::parse_from(["Aftermine"]);
    assert!(!args.debug_server && !args.automation && !args.paused);
    assert!(args.scenario.is_none() && args.replay.is_none() && args.watch.is_none());
    assert_eq!(args.speed, 1.0);
}

#[test]
fn automation_requires_debug_server() {
    assert!(Args::try_parse_from(["aftermine-shell", "--automation"]).is_err());
    let args = Args::try_parse_from(["aftermine-shell", "--debug-server", "--automation"])
        .expect("automation with the debug server should parse");
    assert!(args.debug_server);
    assert!(args.automation);
}

#[test]
fn public_numeric_options_enforce_their_documented_envelopes() {
    assert_eq!(parse_window("640x400"), Ok((640, 400)));
    assert_eq!(parse_window("16384x16384"), Ok((16_384, 16_384)));
    for invalid in ["800", "639x400", "640x399", "16385x400", "640x16385"] {
        assert!(parse_window(invalid).is_err(), "accepted {invalid}");
    }

    for valid in ["0.05", "1", "64"] {
        assert!(parse_speed(valid).is_ok(), "refused {valid}");
    }
    for invalid in ["0", "0.049", "64.1", "NaN", "inf"] {
        assert!(parse_speed(invalid).is_err(), "accepted {invalid}");
    }
}

#[test]
fn modes_that_depend_on_the_debug_server_are_rejected_without_it() {
    for option in ["--automation", "--profile-frames", "--debug-idle-timeout"] {
        let mut args = vec!["aftermine-shell", option];
        if option == "--debug-idle-timeout" {
            args.push("60");
        }
        assert!(Args::try_parse_from(args).is_err(), "accepted {option}");
    }

    assert!(
        Args::try_parse_from([
            "aftermine-shell",
            "--watch",
            "match.json",
            "--scenario",
            "map.json"
        ])
        .is_err()
    );
    assert!(
        Args::try_parse_from([
            "aftermine-shell",
            "--watch",
            "match.json",
            "--replay",
            "save.json"
        ])
        .is_err()
    );
}

#[test]
fn hosting_needs_a_scenario_and_joining_takes_none() {
    let parse = |args: &[&str]| Args::try_parse_from([&["aftermine-shell"], args].concat());
    assert!(parse(&["--host", "0.0.0.0:4200"]).is_err());
    let host = parse(&["--host", "0.0.0.0:4200", "--scenario", "map.json"]).unwrap();
    assert_eq!(host.host.as_deref(), Some("0.0.0.0:4200"));
    let join = parse(&["--join", "10.0.0.2:4200"]).unwrap();
    assert_eq!(join.join.as_deref(), Some("10.0.0.2:4200"));
    for invalid in [
        &["--join", "10.0.0.2:4200", "--scenario", "map.json"][..],
        &["--join", "a:1", "--host", "b:1", "--scenario", "map.json"],
        &[
            "--host",
            "b:1",
            "--scenario",
            "map.json",
            "--replay",
            "save.json",
        ],
        &["--join", "a:1", "--watch", "match.json"],
        &["--join", "a:1", "--paused"],
        &["--join", "a:1", "--speed", "2"],
        &["--host", "b:1", "--scenario", "map.json", "--paused"],
        &["--host", "b:1", "--scenario", "map.json", "--speed", "1"],
    ] {
        assert!(parse(invalid).is_err(), "accepted {invalid:?}");
    }
}

#[test]
fn a_draw_call_has_index_room_for_every_quad_its_vertex_room_holds() {
    let conf = batched(Conf::default());
    let stock = macroquad::conf::Conf::from(Conf::default());
    assert_eq!(
        conf.draw_call_index_capacity / 6,
        conf.draw_call_vertex_capacity / 4
    );
    assert_eq!(
        conf.draw_call_vertex_capacity,
        stock.draw_call_vertex_capacity
    );
    assert_eq!(conf.default_filter_mode, stock.default_filter_mode);
    assert!(conf.update_on.is_none() && stock.update_on.is_none());
}

#[test]
fn only_a_release_flagged_build_tells_lan_peers_it_is_a_release() {
    let release = super::netplay_build_from("abc", "true");
    assert_eq!((release.commit.as_str(), release.release), ("abc", true));
    for flag in ["false", ""] {
        assert!(!super::netplay_build_from("abc", flag).release, "{flag:?}");
    }
}
