use super::*;
use crate::game::Game;
use aftermine_sim::{BuildingId, Command, PlayerId, Scenario, UnitKind};
use std::path::PathBuf;

fn write(game: &Game, meta: ReplayMeta, path: &Path) -> Result<()> {
    write_capture(game.capture_save(), meta, path)
}

pub(crate) fn prepare_load(path: &Path) -> Result<RestoredGame> {
    match prepare(path)? {
        Loaded::Local(game) => Ok(*game),
        Loaded::Lan(_) => anyhow::bail!("a LAN match resumes from Match Setup with its players"),
    }
}

pub fn load(path: &Path) -> Result<Game> {
    prepare_load(path).map(RestoredGame::install)
}

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aftermine-player-save-{}-{}.amsave",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}
fn meta(game: &Game) -> ReplayMeta {
    let mut meta = game.recorder.meta.clone();
    meta.kind = Some("save".into());
    meta.description = Some("before the push".into());
    meta.ticks = Some(game.state.current_tick());
    meta.saved_at = Some(42);
    meta
}

#[test]
fn save_restores_pending_input_history_and_exact_future() {
    let path = Fixture::new();
    let mut original = Game::new(Scenario::skirmish()).unwrap();
    original.advance_ticks(121);
    original.issue(Command::Train {
        building: BuildingId(0),
        kind: UnitKind::Harvester,
    });
    let bank = original.state.player(original.presentation.human).scrap;
    write(&original, meta(&original), &path.0).unwrap();
    assert!(std::fs::read(&path.0).unwrap().starts_with(SAVE_MAGIC));
    let mut restored = load(&path.0).unwrap();
    assert!(restored.clock.paused);
    assert_eq!(restored.state.hash(), original.state.hash());
    assert_eq!(
        restored.recorder.start_tick(),
        0,
        "the save kept its history"
    );
    assert_eq!(
        serde_json::to_value(&restored.recorder.commands).unwrap(),
        serde_json::to_value(&original.recorder.commands).unwrap()
    );
    assert_eq!(*restored.pending, *original.pending);
    assert_eq!(
        restored.state.player(restored.presentation.human).scrap,
        bank
    );
    for _ in 0..120 {
        assert_eq!(restored.do_tick().events, original.do_tick().events);
        assert_eq!(restored.state.hash(), original.state.hash());
    }
    assert!(restored.pending.is_empty());
    assert_eq!(
        restored
            .recorder
            .commands
            .iter()
            .filter(|c| c.command.player == restored.presentation.human
                && matches!(
                    c.command.command,
                    Command::Train {
                        kind: UnitKind::Harvester,
                        ..
                    }
                ))
            .count(),
        1
    );
    assert_eq!(
        serde_json::to_value(&restored.recorder.commands).unwrap(),
        serde_json::to_value(&original.recorder.commands).unwrap()
    );
    assert_eq!(
        crate::game::checkpoint::tests::saved(&restored)["session"]["stats"],
        crate::game::checkpoint::tests::saved(&original)["session"]["stats"]
    );
    assert_eq!(
        restored.presentation.boundary_fog,
        original.presentation.boundary_fog
    );
    let mut recording = restored.recorder.clone();
    recording.meta.ticks = Some(restored.state.current_tick());
    let mut playback = aftermine_kit::playback::Playback::load(recording).unwrap();
    playback.seek(restored.state.current_tick());
    assert_eq!(playback.state.hash(), restored.state.hash());
    // A second save carries the whole history on, needing no other file.
    write(&restored, meta(&restored), &path.0).unwrap();
    let again = load(&path.0).unwrap();
    assert_eq!(again.state.hash(), restored.state.hash());
    assert_eq!(again.recorder.start_tick(), 0);
    assert_eq!(
        serde_json::to_value(&again.recorder.commands).unwrap(),
        serde_json::to_value(&restored.recorder.commands).unwrap()
    );
}
#[test]
fn metadata_reads_stop_before_the_payload_and_corruption_is_checked_on_load() {
    struct MetadataOnly {
        inner: std::io::Cursor<Vec<u8>>,
        limit: u64,
        payload_attempted: bool,
    }
    impl Read for MetadataOnly {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            if self.inner.position().saturating_add(bytes.len() as u64) > self.limit {
                self.payload_attempted = true;
                return Err(std::io::Error::other("catalog touched checkpoint payload"));
            }
            self.inner.read(bytes)
        }
    }
    impl Seek for MetadataOnly {
        fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
            let position = self.inner.seek(from)?;
            if position > self.limit {
                self.payload_attempted = true;
                return Err(std::io::Error::other(
                    "catalog sought into checkpoint payload",
                ));
            }
            Ok(position)
        }
    }
    let path = Fixture::new();
    let game = Game::new(Scenario::skirmish()).unwrap();
    write(&game, meta(&game), &path.0).unwrap();
    let original = std::fs::read(&path.0).unwrap();
    let header_end = 12 + u32::from_le_bytes(original[8..12].try_into().unwrap()) as usize;
    let mut reader = MetadataOnly {
        inner: std::io::Cursor::new(original.clone()),
        limit: header_end as u64,
        payload_attempted: false,
    };
    let info = inspect_reader(&path.0, &mut reader, original.len() as u64).unwrap();
    assert!(!reader.payload_attempted);
    assert_eq!(reader.inner.position(), header_end as u64);
    assert_eq!(info.meta.ticks, Some(0));
    let mut corrupt = original.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    std::fs::write(&path.0, &corrupt).unwrap();
    assert!(
        inspect(&path.0).unwrap().problem.is_none(),
        "header eligibility is not payload validation"
    );
    assert!(
        prepare_load(&path.0).is_err(),
        "checksum protects the payload"
    );
    for bytes in [
        original[..original.len() - 1].to_vec(),
        [original.as_slice(), b"extra"].concat(),
    ] {
        std::fs::write(&path.0, bytes).unwrap();
        assert!(prepare_load(&path.0).is_err());
        assert!(inspect(&path.0).is_err());
    }
    let mut malformed = original;
    malformed[8..12].copy_from_slice(&(MAX_HEADER + 1).fit::<u32>().to_le_bytes());
    std::fs::write(&path.0, malformed).unwrap();
    assert!(prepare_load(&path.0).is_err());
}

#[test]
fn representative_checkpoints_stay_compact_and_continue_exactly() {
    let mut dense = aftermine_kit::bench::mass_battle(250);
    aftermine_kit::bench::all_bots(&mut dense);
    let skyhook: Scenario = serde_json::from_str(include_str!(
        "../../../fixtures/scenarios/skyhook-anchorage.json"
    ))
    .unwrap();
    for scenario in [dense, skyhook] {
        let path = Fixture::new();
        let mut game = Game::new(scenario).unwrap();
        game.advance_ticks(24);
        write(&game, meta(&game), &path.0).unwrap();
        let mut file = std::fs::File::open(&path.0).unwrap();
        let bytes = file.metadata().unwrap().len();
        let header = read_header(&mut file, bytes).unwrap();
        eprintln!(
            "{}: file={bytes}, decoded={}",
            game.scenario.name, header.decoded_bytes
        );
        assert!(
            bytes <= 1024 * 1024,
            "{}: compressed checkpoint grew to {bytes} bytes",
            game.scenario.name
        );
        assert!(
            header.decoded_bytes <= 8 * 1024 * 1024,
            "{}: checkpoint grew to {} decoded bytes",
            game.scenario.name,
            header.decoded_bytes
        );
        let mut restored = prepare_load(&path.0).unwrap().install();
        assert_eq!(game.hash_hex(), restored.hash_hex());
        for _ in 0..24 {
            assert_eq!(game.do_tick().events, restored.do_tick().events);
            assert_eq!(game.hash_hex(), restored.hash_hex());
        }
        assert_eq!(
            serde_json::to_value(&game.recorder.commands).unwrap(),
            serde_json::to_value(&restored.recorder.commands).unwrap()
        );
    }
}

#[test]
fn header_session_mismatch_and_decoding_expansion_are_rejected() {
    let path = Fixture::new();
    let game = Game::new(Scenario::skirmish()).unwrap();
    write(&game, meta(&game), &path.0).unwrap();
    let original = std::fs::read(&path.0).unwrap();
    let end = 12 + u32::from_le_bytes(original[8..12].try_into().unwrap()) as usize;
    let header: serde_json::Value = serde_json::from_slice(&original[12..end]).unwrap();
    for (field, value) in [
        ("version", serde_json::json!(999)),
        ("map", serde_json::json!("different")),
        ("teams", serde_json::json!([2])),
        ("teams", serde_json::json!([1, 1, 1])),
        ("teams", serde_json::json!([])),
        ("teams", serde_json::json!([0, 1, 1])),
        ("teams", serde_json::json!([1, 99])),
        ("decoded_bytes", serde_json::json!(1)),
        ("decoded_bytes", serde_json::json!(MAX_BYTES + 1)),
    ] {
        let mut changed = header.clone();
        changed[field] = value;
        let bytes = serde_json::to_vec(&changed).unwrap();
        let mut file = SAVE_MAGIC.to_vec();
        file.extend(bytes.len().fit::<u32>().to_le_bytes());
        file.extend(bytes);
        file.extend(&original[end..]);
        std::fs::write(&path.0, file).unwrap();
        assert!(prepare_load(&path.0).is_err(), "{field}");
    }
}

#[test]
fn a_save_header_sizes_its_teams_for_the_shelf() {
    let path = Fixture::new();
    let duel = Game::new(Scenario::skirmish()).unwrap();
    write(&duel, meta(&duel), &path.0).unwrap();
    let info = inspect(&path.0).unwrap();
    assert_eq!(info.teams, [1, 1], "a duel's seats each stand alone");

    let scenario = Scenario::load("../scenarios/bridge-town.json").expect("shipped map");
    let pairs = Game::new(scenario).unwrap();
    write(&pairs, meta(&pairs), &path.0).unwrap();
    let info = inspect(&path.0).unwrap();
    assert_eq!(
        info.teams,
        [2, 2],
        "teammates count together, so a 2v2 save never reads as a free-for-all"
    );
    assert!(prepare_load(&path.0).is_ok());
}

#[test]
fn an_uneven_split_reads_as_played_on_save_and_replay_rows() {
    let mut scenario = Scenario::load("../scenarios/great-cut.json").expect("shipped map");
    for (seat, player) in scenario.players.iter_mut().enumerate() {
        player.team = Some(u8::from(seat != 0));
    }
    let mut game = Game::new(scenario).unwrap();
    game.advance_ticks(10);
    let path = Fixture::new();
    write(&game, meta(&game), &path.0).unwrap();
    let info = inspect(&path.0).unwrap();
    assert_eq!(crate::menu::split_format(&info.teams), "1v7");
    assert!(prepare_load(&path.0).is_ok());

    let replay = path.0.with_extension("amreplay");
    let mut record = game.recorder.clone();
    record.meta.ticks = Some(game.state.current_tick());
    aftermine_kit::save_recording(
        &replay,
        &record,
        &aftermine_kit::keyframes::Keyframes::default(),
    )
    .unwrap();
    let info = inspect(&replay).unwrap();
    std::fs::remove_file(&replay).unwrap();
    assert_eq!(crate::menu::split_format(&info.teams), "1v7");
}

#[test]
fn a_lan_save_is_written_and_read_but_resumes_only_through_match_setup() {
    let path = Fixture::new();
    let mut game = Game::new(Scenario::skirmish()).unwrap();
    game.advance_ticks(30);
    let lan = || {
        let manifest = crate::game::checkpoint::LanManifest::new(&game.scenario, PlayerId(0), &[]);
        game.capture_save().for_lan(Vec::new(), manifest)
    };
    let mut lan_meta = meta(&game);
    lan_meta.kind = Some("lan-autosave".into());
    assert!(
        write_capture(game.capture_save(), lan_meta.clone(), &path.0).is_err(),
        "a local match is never written as a LAN save"
    );
    assert!(
        write_capture(lan(), meta(&game), &path.0).is_err(),
        "a LAN match is never written as a local save"
    );
    write_capture(lan(), lan_meta, &path.0).unwrap();
    let info = inspect(&path.0).unwrap();
    assert_eq!(info.meta.kind.as_deref(), Some("lan-autosave"));
    assert!(info.problem.is_none());
    let refused = prepare_load(&path.0).err().unwrap().to_string();
    assert!(refused.contains("resumes from Match Setup"), "{refused}");
    let Loaded::Lan(save) = prepare(&path.0).unwrap() else {
        panic!("a LAN save loads for Match Setup");
    };
    assert_eq!(save.tick(), 30);
    assert_eq!(save.host(), PlayerId(0));
}

/// Rewrites the save at `path` as one sim `sim` wrote, after `edit`
/// changes its checkpoint.
fn rewrite(path: &Path, sim: u32, edit: impl FnOnce(&mut serde_json::Value)) {
    let (mut header, payload) = read_payload(path).unwrap();
    let checkpoint: GameCheckpoint = decode(&payload).unwrap();
    let mut json = serde_json::to_value(&checkpoint).unwrap();
    json["session"]["sim_version"] = serde_json::json!(sim);
    edit(&mut json);
    // Bound as the build that wrote this world would have bound it.
    let session = &json["session"];
    if let (Ok(scenario), Ok(world)) = (
        serde_json::from_value::<Scenario>(session["scenario"].clone()),
        serde_json::from_value::<aftermine_sim::ForeignState>(session["state"].clone()),
    ) {
        json["session"]["snapshot_binding"] =
            serde_json::json!(chassis::hash::state_hash(&(&scenario, world.hash())));
    }
    let mut cbor = Vec::new();
    ciborium::into_writer(&json, &mut cbor).unwrap();
    let compressed = aftermine_kit::compression::compress(&cbor, None, LEVEL).unwrap();
    header.meta.sim_version = sim;
    header.compressed_bytes = compressed.len() as u64;
    header.decoded_bytes = cbor.len() as u64;
    let head = serde_json::to_vec(&header).unwrap();
    let mut file = SAVE_MAGIC.to_vec();
    file.extend(head.len().fit::<u32>().to_le_bytes());
    file.extend(head);
    file.extend(compressed);
    std::fs::write(path, file).unwrap();
}

#[test]
fn a_save_from_another_sim_loads_fitted_to_todays_stats_and_records_from_the_save() {
    let path = Fixture::new();
    let mut original = Game::new(Scenario::skirmish()).unwrap();
    original.advance_ticks(121);
    write(&original, meta(&original), &path.0).unwrap();
    assert!(
        load(&path.0).unwrap().recorder.origin.is_none(),
        "a save from this sim keeps its whole history"
    );

    let max_hp = original.state.units()[0].kind.stats().max_hp;
    rewrite(&path.0, SIM_VERSION + 1, |json| {
        json["session"]["state"]["units"][0]["hp"] = serde_json::json!(max_hp + 5);
        // History is skipped unread: a command shape that changed since
        // would otherwise refuse the save.
        json["history"] = serde_json::json!({"a_removed_command": 1});
    });
    assert!(inspect(&path.0).unwrap().problem.is_none());
    let restored = load(&path.0).unwrap();
    assert_eq!(restored.state.units()[0].hp, max_hp);
    assert_eq!(
        restored
            .recorder
            .origin
            .as_ref()
            .map(|_| restored.recorder.start_tick()),
        Some(original.state.current_tick()),
        "the old history would replay under new rules, so recording starts at the save"
    );
}

#[test]
fn a_save_from_another_sim_that_no_longer_reads_is_refused_as_such() {
    let path = Fixture::new();
    let game = Game::new(Scenario::skirmish()).unwrap();
    write(&game, meta(&game), &path.0).unwrap();
    rewrite(&path.0, SIM_VERSION + 1, |json| {
        json["session"]["state"]["units"][0]["kind"] = serde_json::json!("a_removed_kind");
    });
    let error = prepare_load(&path.0).err().unwrap();
    assert!(error.downcast_ref::<OtherSim>().is_some(), "{error:#}");

    std::fs::write(&path.0, b"not a save").unwrap();
    let error = prepare_load(&path.0).err().unwrap();
    assert!(error.downcast_ref::<OtherSim>().is_none(), "{error:#}");
}

#[test]
fn a_save_this_sim_wrote_under_other_stats_loads_fitted_too() {
    // Every build between two releases stamps one sim version, so a save
    // carried across a stats change keeps its stamp.
    let path = Fixture::new();
    let mut original = Game::new(Scenario::skirmish()).unwrap();
    original.advance_ticks(121);
    write(&original, meta(&original), &path.0).unwrap();
    let max_hp = original.state.units()[0].kind.stats().max_hp;
    rewrite(&path.0, SIM_VERSION, |json| {
        json["session"]["state"]["units"][0]["hp"] = serde_json::json!(max_hp + 5);
    });
    let restored = load(&path.0).unwrap();
    assert_eq!(restored.state.units()[0].hp, max_hp);
    assert!(restored.recorder.origin.is_some());

    write(&original, meta(&original), &path.0).unwrap();
    rewrite(&path.0, SIM_VERSION, |json| {
        json["session"]["state"]["units"][0]["kind"] = serde_json::json!("a_removed_kind");
    });
    let error = prepare_load(&path.0).err().unwrap();
    assert!(
        error.downcast_ref::<OtherSim>().is_none(),
        "a save this sim cannot read is damaged, not foreign: {error:#}"
    );
}
