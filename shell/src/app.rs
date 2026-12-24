//! The session coordinator: [`App`] owns everything that outlives a
//! screen, [`Screen`] owns everything that does not.
//!
//! Frame order is fixed and matters; `docs/shell-architecture.md` lists it.
//!
//! Every screen variant carries that screen's complete state, so a mode
//! without its payload is unrepresentable.

mod audio;
mod background_save;
mod debug;
mod persistence;
mod screen;
mod screen_flow;
mod screenshot;
mod ui_view;

use crate::debug_server::IncomingRequest;
use crate::frame_profile::{FrameObservation, FrameProfiler};
use crate::frame_time::FrameTime;
use crate::game::{Game, SoundKind};
use crate::menu::PreviewCache;
use crate::numeric;
use crate::screens::about::AboutScreen;
use crate::screens::codex::CodexScreen;
use crate::screens::final_map::FinalMapScreen;
use crate::screens::home::HomeScreen;
use crate::screens::lobby::LobbyScreen;
use crate::screens::pause::PauseScreen;
use crate::screens::playback::PlaybackSession;
use crate::screens::results::ResultsScreen;
use crate::screens::settings::SettingsScreen;
use crate::screens::shelf::Shelf;
use crate::screens::wizard::launch::{PersonalitySeedSource, hosted_scenario, launch};
use crate::screens::wizard::{NewMatchDraft, Out as WizardOut, Step as WizardStep, Wizard};
use crate::{Args, assets, autosave, config, input, render, screens, theme};
use aftermine_kit::diagnostics::{Stage, StageGuard};
use aftermine_protocol::{Key, MouseButton, RawEvent, Request};
use aftermine_sim::Scenario;
use anyhow::{Context, Result};
use macroquad::prelude::*;
use screen::{Screen, ScreenKind};
use std::sync::mpsc::Receiver;

/// Everything that outlives a screen: the live session, the config,
/// the input funnel, and the presentation caches.
struct App {
    /// The parsed command line — session flags like `--paused` apply to
    /// every fresh match, not just the first.
    args: Args,
    /// Presentation config, persisted on change.
    config: config::Config,
    /// The settings this device shares with the player's others.
    settings_sync: config::sync::SettingsSync,
    /// Keeps this device's copy of the settings off the frame thread.
    settings_writer: config::writer::Writer,
    /// The live (or backdrop) game session.
    game: Game,
    /// The wizard's remembered choices. Lives here, not in the wizard, so
    /// Home -> Wizard -> Back -> Wizard keeps the map pick and dials.
    draft: NewMatchDraft,
    /// Shell-only entropy for New Match opponent identities. A base is
    /// consumed only when the wizard launches; the resulting exact seeds live
    /// in the scenario and are thereafter replay data.
    personality_seeds: PersonalitySeedSource,
    /// The match playing behind Home. A real match unloads it, and the next
    /// Home picks again.
    home_backdrop: crate::home_backdrop::HomeMatch,
    /// The one input funnel.
    input: input::InputState,
    /// Map preview textures for the browser and setup screens.
    previews: PreviewCache,
    /// A menu-context error line (message, wall-clock deadline): map
    /// and launch failures report here and the menus stay up — the
    /// in-game toast strip only draws with the HUD.
    menu_notice: Option<screen_flow::MenuNotice>,
    /// Messages for the player, delivered to whatever screen is up once
    /// the frame's transitions settle.
    notices: Vec<Notice>,
    /// When the current screen's coaching text shows.
    hint_clock: crate::hints::HintClock,
    /// Window-size persistence: written once the size has been stable
    /// for a second, so a live resize does not save every intermediate
    /// size.
    pending_size: Option<((u32, u32), f64)>,
    /// Modifier truth for chord capture: tracked globally from raw
    /// events, every frame, whatever the screen — a Ctrl pressed on one
    /// screen must still read held after a switch, or Controls captures
    /// phantom bare chords.
    capture_ctrl: bool,
    /// See `capture_ctrl`.
    capture_shift: bool,
    /// Events injected over the debug socket, consumed next frame.
    injected: Vec<RawEvent>,
    /// The platform's game controllers. Automation shells, which never
    /// read hardware, have none.
    pads: Option<crate::pad::Pads>,
    /// The left stick as menu arrows, between frames.
    menu_stick: crate::menu_stick::MenuStick,
    /// Screenshot requests parked until after this frame renders.
    pending_shots: Vec<screenshot::PendingScreenshot>,
    /// The one texture atlas and its source rects.
    sprites: assets::Sprites,
    /// The generated clips.
    sounds: assets::Sounds,
    /// The rate-limiting clip player.
    mixer: crate::mixer::Mixer,
    /// Menu clicks and refusals, heard whatever session is on screen.
    ui_sounds: Vec<(SoundKind, Option<Vec2>)>,
    /// Continuously running score beds and their pure crossfade state.
    ///
    /// Automation leaves this absent so a driven shell never starts
    /// long-lived audio sources merely to take screenshots.
    soundtrack: Option<crate::soundtrack::Soundtrack>,
    /// Opt-in bounded native-frame timing, queried over the debug socket.
    frame_profiler: FrameProfiler,
    report_job: crate::diagnostic_report::ReportJob,
    performance: crate::performance::Performance,
    persistence: persistence::Worker,
    persistence_result: Option<Result<persistence::Output>>,
    catalog_id: Option<u64>,
    catalog_delete: Option<persistence::Deletion>,
    /// When to scan again for records still downloading from iCloud.
    catalog_rescan: Option<std::time::Duration>,
    /// The record changes the last catalog scan began after: iCloud Drive
    /// folder changes plus mirror passes that changed local records.
    catalog_cloud: u64,
    /// When Home or the shelf next asks the mirror for records other
    /// devices changed through CloudKit; `None` when records never mirror,
    /// as in a workspace or automation run.
    mirror_at: Option<std::time::Duration>,
    /// Autosave slots of abandoned matches, deleted once no save can still
    /// be writing them.
    discarded: Vec<crate::autosave::SaveSlot>,
    /// Presented frames in a row spent in live play; the suspension
    /// pause reads it to tell a stalled match from a heavy transition.
    live_streak: u8,
    /// The on-screen keyboard this app last asked for, if any.
    soft_keyboard: Option<crate::text_field::Keyboard>,
    /// Whether this app last asked the system to keep the screen awake;
    /// each ask is a round trip to the system, so only a change is sent.
    screen_awake: Option<bool>,
    /// The line of text the on-screen keyboard last heard, on a TV: none
    /// before the first, when it still shows the fork's placeholder.
    keyboard_text: Option<String>,
    /// The running LAN match's link, pumped every frame while a screen
    /// holds the match, so menus sit over a running match.
    net: Option<crate::netplay::Link>,
    /// A departed host's connections, still flushing the deciding batches.
    lingering: Option<crate::netplay::Lingering>,
    /// The LAN match waited for a lost player as of the last frame.
    net_waiting: bool,
    /// The ticket of the LAN seat this client plays, kept on disk.
    ticket: crate::rejoin_ticket::Keeper,
    /// Home asking the ticket's host whether the seat still waits, and when
    /// it started asking.
    probe: Option<(
        std::thread::JoinHandle<crate::rejoin_ticket::Probed>,
        std::time::Duration,
    )>,
    /// When Home asks again.
    next_probe: std::time::Duration,
    /// The seat Home offers back, as its host confirmed.
    offer: Option<crate::rejoin_ticket::Ticket>,
    /// The app's own save of the running match, while it runs.
    autosave_id: Option<persistence::BackgroundJob>,
    /// When the app next saves the running match on its own.
    background: background_save::Schedule,
    /// When the host tries again after its own save failed.
    autosave_retry: Option<std::time::Duration>,
    /// The session clock the lobby and the link read.
    clock: std::time::Instant,
    /// The display's refresh, once the platform reports one.
    refresh: Option<crate::pacing::Refresh>,
    /// The rate frames present at, which sizes each frame's catch-up work;
    /// none while the refresh is unknown.
    paced: Option<crate::pacing::Rate>,
    /// When the player last gave input, which holds a still screen at its
    /// full rate for a moment.
    quiet: crate::pacing::Quiet,
    /// The frame interval last asked of the platform; none before the
    /// first ask.
    interval: Option<u32>,
    /// The shell's own pacing, where the platform presents faster than
    /// asked.
    fallback: crate::pacing::Fallback,
    /// When the presented frame began, on the session clock.
    frame_began: std::time::Duration,
}

/// A viewer over the live match's record so far; the match waits untouched.
fn live_playback(game: &Game) -> Result<PlaybackSession> {
    let mut replay = game.recorder.clone();
    replay.meta.ticks = Some(game.state.current_tick());
    PlaybackSession::watch(aftermine_kit::Recording {
        replay,
        keyframes: game.keyframes.encoded(),
    })
}

#[expect(clippy::too_many_lines, reason = "startup and the native frame loop")]
pub(crate) async fn run(args: Args) -> Result<()> {
    crate::paths::look_up_cloud();
    let review_font = std::env::var_os("AFTERMINE_REVIEW_FONT")
        .map(std::fs::read)
        .transpose()
        .context("reading AFTERMINE_REVIEW_FONT")?;
    let mut font = load_ttf_font_from_bytes(
        review_font
            .as_deref()
            .unwrap_or(include_bytes!("../../assets/fonts/ChakraPetch-Medium.ttf")),
    )?;
    font.set_filter(FilterMode::Linear);
    macroquad::text::set_default_font(font.clone());
    crate::typography::install(font);
    match aftermine_kit::diagnostics::Monitor::start(
        crate::paths::diagnostics_dir(),
        crate::build_identity(),
    ) {
        Ok(monitor) => {
            // Frames run inside a callback from Apple's code, which no panic
            // can unwind out of, so there a fatal one ends the app either way.
            let monitor = if cfg!(target_vendor = "apple") {
                monitor.stop_at_fatal_panics()
            } else {
                monitor
            };
            drop(monitor.install());
        }
        Err(error) => eprintln!("Diagnostics unavailable: {error}"),
    }
    // Subscribe to hardware input before the prologue: the whole load
    // below runs inside frame 1, and events dispatched before the
    // subscriber exists are discarded, not queued. Automation shells
    // stay unarmed — they never poll, so a queue would never drain.
    if !args.automation {
        input::arm_hardware();
    }
    let mut config = config::Config::load();
    // A packaged copy's settings follow the player through iCloud, like its
    // saves; workspace and automation runs keep theirs to themselves.
    let mirror = crate::paths::bundled() && !args.automation;
    if mirror {
        crate::cloud_mirror::start();
    }
    let (settings_sync, synced) =
        config::sync::SettingsSync::open(crate::paths::bundled() && !args.automation, &mut config);
    // The install ID picks the default name, which must stay the same from
    // launch to launch. Automation runs keep the first name, so their walks
    // read the same every run.
    let made_id = !args.automation && config.install_id.is_none();
    if made_id {
        config.install_id();
    }
    if (synced || made_id)
        && let Err(error) = config.save()
    {
        eprintln!("could not save settings: {error}");
    }
    apply_presentation(&config);
    let sprites = assets::Sprites::load()?;
    crate::audio_engine::start();
    let sounds = assets::Sounds::load()?;
    let soundtrack = if args.automation {
        None
    } else {
        crate::soundtrack::Soundtrack::start()
            .inspect_err(|error| eprintln!("no music: {error:#}"))
            .ok()
    };

    let mut game = if let Some(path) = &args.replay {
        let replay =
            aftermine_kit::load_replay(path).with_context(|| format!("loading replay {path}"))?;
        Game::from_replay(replay)?
    } else {
        let scenario = match &args.scenario {
            Some(path) => Scenario::load(path).with_context(|| format!("loading {path}"))?,
            None => Scenario::skirmish(),
        };
        Game::new(scenario)?
    };
    game.crash_dumps = crate::paths::diagnostics_dir();
    game.clock.paused = args.paused;
    game.clock.speed = args.speed;

    // Launched for a purpose (a scenario, a resume, or an agent socket)?
    // Straight into the game. Everyone else — automation and humans
    // alike — starts cold at the Home front door.
    let purposeful =
        (args.debug_server && !args.automation) || args.scenario.is_some() || args.replay.is_some();
    let build = crate::netplay_build();
    let mut draft = NewMatchDraft::default();
    let mut screen = if let Some(address) = &args.host {
        draft.player_name = Some(config.name());
        Screen::Wizard(Wizard::host(
            game.scenario.clone(),
            args.scenario.as_ref().map(std::path::PathBuf::from),
            &mut draft,
            address,
        ))
    } else if let Some(typed) = &args.join {
        let name = config.name();
        let screen = match crate::netplay::parse_join_address(typed) {
            // The launch already made and saved the install ID: a join
            // never runs under automation.
            Ok(address) => LobbyScreen::waiting(crate::netplay::Lobby::Client(
                crate::netplay::ClientLobby::new(&address, &build, name, config.install_id()),
            )),
            Err(reason) => LobbyScreen::failed(name.as_str(), typed, reason.to_owned()),
        }
        .discovering();
        Screen::Lobby {
            screen: Box::new(screen),
            back: Box::new(Screen::Home(HomeScreen::open())),
        }
    } else if let Some(path) = &args.watch {
        let mut session = PlaybackSession::open(path)?;
        // The clock flags drive whichever session is visible: a viewer
        // launch applies them to the transport, not the hidden match.
        session.clock.paused = args.paused;
        session.clock.speed = args.speed;
        Screen::Playback {
            session: Box::new(session),
            back: Box::new(Screen::Home(HomeScreen::open())),
        }
    } else if purposeful {
        Screen::Playing
    } else if !config.cold_open_seen && !args.automation {
        Screen::ColdOpen(screens::cold_open::ColdOpenScreen::default())
    } else {
        let home = HomeScreen::open();
        Screen::Home(home)
    };

    // The title-bar close and Cmd-Q must reach the autosave path: left
    // to macroquad they exit the process before any save runs.
    prevent_quit();

    let debug_rx: Option<Receiver<IncomingRequest>> = if args.debug_server {
        let limits = aftermine_protocol::framing::Limits {
            idle_timeout: std::time::Duration::from_secs(args.debug_idle_timeout),
            ..Default::default()
        };
        let rx = crate::debug_server::spawn(args.port, limits)?;
        Some(rx)
    } else {
        None
    };

    let profile_frames = args.profile_frames;
    let personality_seeds = PersonalitySeedSource::for_session(args.automation);
    let mut app = App {
        args,
        config,
        settings_sync,
        settings_writer: config::writer::Writer::open(),
        game,
        draft,
        personality_seeds,
        home_backdrop: crate::home_backdrop::HomeMatch::Unloaded,
        input: input::InputState::new(),
        previews: PreviewCache::default(),
        menu_notice: None,
        notices: Vec::new(),
        hint_clock: crate::hints::HintClock::default(),
        pending_size: None,
        capture_ctrl: false,
        capture_shift: false,
        injected: Vec::new(),
        pads: None,
        menu_stick: crate::menu_stick::MenuStick::default(),
        pending_shots: Vec::new(),
        sprites,
        sounds,
        mixer: crate::mixer::Mixer::default(),
        ui_sounds: Vec::new(),
        soundtrack,
        frame_profiler: FrameProfiler::new(profile_frames),
        report_job: crate::diagnostic_report::ReportJob::default(),
        persistence: persistence::Worker::new()?,
        persistence_result: None,
        catalog_id: None,
        catalog_delete: None,
        catalog_rescan: None,
        catalog_cloud: 0,
        mirror_at: mirror.then_some(std::time::Duration::ZERO),
        discarded: Vec::new(),
        performance: crate::performance::Performance::default(),
        live_streak: 0,
        soft_keyboard: None,
        screen_awake: None,
        keyboard_text: None,
        net: None,
        lingering: None,
        net_waiting: false,
        ticket: crate::rejoin_ticket::Keeper::new(crate::paths::rejoin_ticket()),
        probe: None,
        next_probe: std::time::Duration::ZERO,
        offer: None,
        autosave_id: None,
        background: background_save::Schedule::default(),
        autosave_retry: None,
        clock: std::time::Instant::now(),
        refresh: None,
        paced: None,
        quiet: crate::pacing::Quiet::default(),
        interval: None,
        fallback: crate::pacing::Fallback::default(),
        frame_began: std::time::Duration::ZERO,
    };
    // A rerun pass re-enters the loop inside the same presented frame;
    // the frame's starting screen is the one recorded before it.
    let mut rerun_pass = false;
    let mut began_playing = false;
    // The live match and its tick when the presented frame began, so the
    // background save can tell whether the match played during it.
    let mut live_start = (app.game.slot.clone(), app.game.state.current_tick());

    loop {
        match app.report_job.poll() {
            Some(Ok(text)) if !text.is_empty() => app.notify(text, false),
            Some(Err(failure)) => app.notify_failure(failure.line, failure.cause),
            Some(Ok(_)) | None => {}
        }
        app.report_settings();
        // The display can change under the window, as when it moves to
        // another display.
        app.refresh =
            macroquad::miniquad::window::refresh_rate().and_then(crate::pacing::Refresh::from_hz);
        let visible = screen.visible(&app.game);
        aftermine_kit::diagnostics::frame(aftermine_kit::diagnostics::FrameContext {
            screen: screen.profile_mode(),
            tick: visible.state().current_tick(),
            units: visible.state().units().len(),
            buildings: visible.state().buildings().len(),
            speed: visible.speed(),
            width: numeric::to_u32(screen_width()),
            height: numeric::to_u32(screen_height()),
            dpi: f64::from(macroquad::miniquad::window::dpi_scale()),
            paused: screen.kind().veils_match() || visible.paused(),
            minimized: input::reported_minimized(),
        });
        let input_diagnostic_scope = visible_stage(&screen, &app, Stage::Input);
        let first_pass = !std::mem::take(&mut rerun_pass);
        if first_pass {
            began_playing = screen.kind() == ScreenKind::Playing;
            live_start = (app.game.slot.clone(), app.game.state.current_tick());
        }
        if let Some(rx) = &debug_rx {
            while let Ok(incoming) = rx.try_recv() {
                // An injected event is consumed by the NEXT frame; any
                // query drained after it in the same burst would answer
                // from the pre-input frame. Hold the rest of the queue
                // until the event has actually been felt.
                let holds_queries = matches!(incoming.request, Request::InjectEvent { .. });
                let before = screen.kind();
                debug::handle_request(incoming, &mut app, &mut screen);
                screen_flow::settle(&mut app, before, &screen);
                if holds_queries {
                    break;
                }
            }
        }

        drop(input_diagnostic_scope);
        // After the requests, so a script's first frame already takes its step.
        let time = FrameTime::measure(
            if app.frame_profiler.scripted() {
                crate::frame_script::FRAME_SECONDS
            } else {
                crate::frame_time::reported(
                    macroquad::miniquad::window::display_frame_time(),
                    get_frame_time(),
                )
            },
            app.paced,
        );
        // A suspended app's listening sockets stop answering, so a host
        // listens afresh once it is back. Nothing promises the system kept
        // the keep-awake ask while the app was away, so it is asked again.
        if screen_flow::suspended(time.raw) {
            app.screen_awake = None;
            if let Some(link) = &mut app.net {
                link.relisten();
            }
            if let Screen::Wizard(wizard) = &mut screen {
                wizard.relisten();
            }
        }
        if first_pass
            && let Some(paused) = app
                .frame_profiler
                .step_script(&mut screen.visible_presentation(&mut app.game).camera)
        {
            app.game.clock.paused = paused;
        }
        let screen_diagnostic_scope = visible_stage(&screen, &app, Stage::Draw);
        // Debug requests are control-plane work between presented frames, not
        // native frame work. Start timing after draining them so Resume and
        // status polling cannot become an artificial slow frame.
        let performance_started = app.performance.begin(
            app.config.performance_display,
            screen.kind().performance_context(),
        );
        let frame_started = if app.frame_profiler.enabled() {
            performance_started.or_else(|| Some(std::time::Instant::now()))
        } else {
            None
        };
        let frame_tick_start = screen.visible(&app.game).tick();
        let frame_mode = screen.profile_mode();
        app.poll_persistence(&mut screen);
        // The camera never queries the window itself; feed it the viewport
        // once per frame (handles live resizes, keeps camera math pure),
        // then advance any zoom glide. Menus take the same injection —
        // their update logic runs headless in tests on the default size.
        app.game
            .presentation
            .camera
            .set_viewport(vec2(screen_width(), screen_height()));
        render::set_viewport(screen_width(), screen_height());
        // A rerun pass shares its frame's time; the glide moves once.
        if first_pass {
            app.game.presentation.camera.update(time.presentation);
        }

        let input_diagnostic_scope = visible_stage(&screen, &app, Stage::Input);
        let mut events = hardware_events(first_pass && !app.args.automation, || {
            let mut events = input::poll_events(screen.text_entry());
            app.pads
                .get_or_insert_with(crate::pad::Pads::open)
                .poll(&mut events);
            events
        });
        events.append(&mut app.injected);
        if !events.is_empty() {
            app.quiet.hear(app.clock.elapsed());
        }
        // Start-of-frame modifier truth, saved before the fold below:
        // the Controls capture replays this frame's edges in order from
        // this baseline, so a chord fully pressed AND released inside
        // one frame still reads its modifiers as of the main key-down.
        let (ctrl_at_frame_start, shift_at_frame_start) = (app.capture_ctrl, app.capture_shift);
        let text_entry = screen.text_entry();
        for e in &events {
            track_pointer_position(&mut app.input.mouse, e);
            input::track_hands(&mut app.input, e, text_entry);
            match e {
                RawEvent::KeyDown { key: Key::Ctrl } => app.capture_ctrl = true,
                RawEvent::KeyUp { key: Key::Ctrl } => app.capture_ctrl = false,
                RawEvent::KeyDown { key: Key::Shift } => app.capture_shift = true,
                RawEvent::KeyUp { key: Key::Shift } => app.capture_shift = false,
                _ => {}
            }
        }

        drop(input_diagnostic_scope);
        let now = app.clock.elapsed();
        if let Some(link) = &mut app.net
            && let Some(end) = link.pump(&mut app.game, now)
        {
            let before = screen.kind();
            screen = app.end_network_match(end, screen);
            screen_flow::settle(&mut app, before, &screen);
        }
        if let Some(link) = &mut app.net
            && let Some(game) = link.take_rejoined()
        {
            app.rejoin(*game);
        }
        app.keep_ticket(now);
        app.lan_autosave();
        if app
            .lingering
            .as_mut()
            .is_some_and(|lingering| !lingering.pump(now))
        {
            app.lingering = None;
        }
        let before = screen.kind();
        screen = report_under_menu(&app.game, screen);
        screen_flow::settle(&mut app, before, &screen);
        let before = screen.kind();
        let screen_frame = screen_flow::update_and_draw(
            &mut app,
            screen,
            events,
            time,
            ctrl_at_frame_start,
            shift_at_frame_start,
        )?;
        gl_use_default_material();
        screen = screen_frame.screen;
        // Before any rerun: the next pass belongs to the new screen.
        screen_flow::settle(&mut app, before, &screen);
        screen_flow::deliver_notices(
            &mut app.notices,
            &mut app.game,
            &mut app.menu_notice,
            &mut screen,
        );
        let rerun = screen_frame.rerun;
        let profile_frame_active = screen_frame.profile_frame_active;
        if rerun {
            app.performance.reset();
            record_profile_frame(
                &mut app,
                &screen,
                frame_mode,
                profile_frame_active,
                frame_tick_start,
                frame_started,
            );
            rerun_pass = true;
            continue;
        }
        let played = if app.game.slot == live_start.0 {
            app.game.state.current_tick().saturating_sub(live_start.1)
        } else {
            0
        };
        app.background_save(&screen, played);

        // The menu-context error line draws over whichever menu is up;
        // the gameplay screens speak through the HUD's toast strip.
        if !screen.kind().gameplay()
            && let Some(notice) = &mut app.menu_notice
        {
            if let Some(msg) = notice.show(get_time()) {
                let s = render::ui_scale();
                let width = measure_text(
                    msg,
                    None,
                    numeric::font_size(crate::theme::Type::Body.at(s)),
                    1.0,
                )
                .width;
                let y = if screen.kind().notice_over_actions() {
                    screens::results::action_rects(1, vec2(screen_width(), screen_height()), s)[0].y
                        - 10.0 * s
                } else {
                    screen_height() - 48.0 * s
                };
                draw_text(
                    msg,
                    (screen_width() - width) * 0.5,
                    y,
                    crate::theme::Type::Body.at(s),
                    theme::TEXT_DANGER,
                );
            } else {
                app.menu_notice = None;
            }
        }

        // Off the desktop the player types through the system keyboard,
        // which follows the focused text field: every way out of a field
        // hides it, its layout follows the field's kind, and a tap on a
        // field brings back one the player dismissed.
        let mut form = screen.form();
        let refocus = form
            .as_deref_mut()
            .is_some_and(crate::text_field::Form::take_keyboard_request);
        let wanted = form.as_deref().map(crate::text_field::Form::keyboard);
        if !crate::platform::PLATFORM.desktop() {
            if let Some(kind) = wanted
                && wanted != app.soft_keyboard
            {
                macroquad::miniquad::window::set_keyboard_type(kind.native());
            }
            if crate::platform::PLATFORM == crate::platform::Platform::Tv
                && let Some(text) = form.as_deref().map(crate::text_field::Form::keyboard_text)
                && crate::text_field::keyboard_text_is_stale(app.keyboard_text.as_deref(), text)
            {
                macroquad::miniquad::window::set_keyboard_text(text);
                app.keyboard_text = Some(text.to_owned());
            }
            if let Some(show) = crate::text_field::keyboard_change(
                crate::platform::PLATFORM,
                wanted.is_some(),
                app.soft_keyboard.is_some(),
                refocus,
            ) {
                macroquad::miniquad::window::show_keyboard(show);
            }
            app.soft_keyboard = wanted;
        }
        // The system counts only touches as activity, so a match or replay
        // played with a controller would dim and sleep.
        let held = screen_flow::held_for_controller(&app.game, &app.input);
        let awake = screen.keeps_screen_awake(&app.game, held);
        if app.screen_awake != Some(awake) {
            aftermine_apple_bridge::application::keep_screen_awake(awake);
            app.screen_awake = Some(awake);
        }
        if let Some(pads) = &mut app.pads {
            pads.offer_presses_to_system(screen.kind().top_screen());
        }
        audio::frame(&mut app, &mut screen, time.presentation);

        screenshot::serve(&mut app);
        // Persist the window size once it has settled.
        let live = (
            numeric::to_u32(screen_width()),
            numeric::to_u32(screen_height()),
        );
        // Explicit --window runs (the UX matrix) and automation must
        // not overwrite the human's remembered size.
        let persist_size = app.args.window.is_none() && !app.args.automation;
        if persist_size && live.0 >= 640 && live.1 >= 400 && live != app.config.window {
            match app.pending_size {
                Some((size, since)) if size == live => {
                    if get_time() - since > 1.0 {
                        app.config.window = live;
                        app.save_settings();
                        app.pending_size = None;
                    }
                }
                _ => app.pending_size = Some((live, get_time())),
            }
        } else {
            app.pending_size = None;
        }

        if is_quit_requested() {
            // Everything a quit must not lose: any settled-but-unwritten
            // window size, and the live session as an autosave. A failed
            // autosave swallows the quit (prevent_quit is in force) and
            // raises the failure dialog instead of exiting over data loss.
            app.save_settings();
            // Screens opened from Pause still hold the paused match behind
            // them, so a quit there saves it; a front-door screen holds
            // none, and saving the match left behind it would replace that
            // match's resumable save, unless that match finished and still
            // owes its record.
            let intent =
                persistence::Intent::quit(screen.holds_live_match() || app.owes_finished_record());
            if let Screen::Busy(busy) = &mut screen {
                busy.request_quit();
            } else {
                let before = screen.kind();
                screen = app.persistence_screen(intent, screen);
                screen_flow::settle(&mut app, before, &screen);
            }
        }

        app.performance.finish(performance_started);
        record_profile_frame(
            &mut app,
            &screen,
            frame_mode,
            profile_frame_active,
            frame_tick_start,
            frame_started,
        );

        drop(screen_diagnostic_scope);
        match screen.kind() {
            ScreenKind::Playing => app.home_backdrop.unload(),
            // A match left for Home stays loaded until the next one
            // replaces it; only its textures go.
            ScreenKind::Home => app.game.presentation.release_textures(),
            _ => {}
        }
        app.live_streak = next_live_streak(
            app.live_streak,
            began_playing,
            screen.kind() == ScreenKind::Playing,
        );
        // Harnesses and measurements see every frame the display offers.
        let uncapped = app.args.debug_server || app.args.automation || app.frame_profiler.enabled();
        let interval = crate::pacing::pace(
            app.config.frame_rate,
            app.refresh,
            app.idle(&screen, held),
            uncapped,
        );
        if app.interval != Some(interval) {
            macroquad::miniquad::window::set_frame_interval(interval);
            app.interval = Some(interval);
        }
        app.paced = app.refresh.map(|refresh| refresh.every(interval));
        let wait_diagnostic_scope = visible_stage(&screen, &app, Stage::Present);
        app.hold_frame(interval, uncapped);
        next_frame().await;
        drop(wait_diagnostic_scope);
        app.begin_frame(interval);
    }
}

/// A LAN match runs under its menu and can end there; the report replaces a
/// menu built for the running match.
fn report_under_menu(game: &Game, screen: Screen) -> Screen {
    if screen.built_for_running_match()
        && game.net_role().is_some()
        && game.state.result().is_some()
        && game.end_stats.is_some()
    {
        Screen::Results(ResultsScreen::open(true))
    } else {
        screen
    }
}

/// The Surrender row shares the simulation's seat command gate.
fn can_surrender(game: &Game) -> bool {
    game.state.accepts_commands(game.presentation.human)
}

/// Where the local seat stands, for the pause menu to follow.
fn standing(game: &Game) -> screens::pause::Standing {
    if game.state.result().is_some() {
        screens::pause::Standing::Decided
    } else if can_surrender(game) {
        screens::pause::Standing::Playing
    } else {
        screens::pause::Standing::Out
    }
}

/// The pause rows for the live match; a LAN match keeps running under
/// its menu and offers no save or restart.
fn pause_menu(game: &Game) -> PauseScreen {
    let pause = PauseScreen::open(game.state.result().is_some(), can_surrender(game));
    if let Some(role) = game.net_role() {
        pause.for_lan_match(role)
    } else if game.tutorial.is_some() {
        pause.for_lesson()
    } else {
        pause
    }
}

fn visible_stage(screen: &Screen, app: &App, stage: Stage) -> Option<StageGuard<'static>> {
    aftermine_kit::diagnostics::stage(stage, screen.visible(&app.game).tick())
}

fn record_profile_frame(
    app: &mut App,
    screen: &Screen,
    mode: &str,
    active_playing: bool,
    tick_start: u64,
    started: Option<std::time::Instant>,
) {
    let Some(started) = started else {
        return;
    };
    let work_ms = started.elapsed().as_secs_f64() * 1000.0;
    // Flush here so submission lands in a timed block instead of inside
    // `next_frame`, where it can't be told apart from waiting for the display.
    let submit_started = std::time::Instant::now();
    set_default_camera();
    let submit_ms = submit_started.elapsed().as_secs_f64() * 1000.0;
    app.frame_profiler.wait_for_gpu();
    let state = screen.visible(&app.game).state();
    app.frame_profiler.record(FrameObservation {
        mode,
        active_playing,
        tick_start,
        tick_end: state.current_tick(),
        work_ms,
        submit_ms,
        units: state.units().len(),
        buildings: state.buildings().len(),
    });
}

/// Keeps the cross-screen cursor position current even when a click arrives
/// without a preceding move event, as injected and some native clicks do.
fn track_pointer_position(mouse: &mut Vec2, event: &RawEvent) {
    match *event {
        RawEvent::MouseMove { x, y }
        | RawEvent::MouseDown { x, y, .. }
        | RawEvent::MouseUp { x, y, .. } => *mouse = vec2(x, y),
        _ => {}
    }
}

/// Hands the settings the renderer keeps in its own globals over to it.
fn apply_presentation(config: &config::Config) {
    render::set_user_scale(config.ui_scale);
    render::set_reduced_motion(config.reduced_motion);
    render::set_team_colors(config.team_colors);
    render::set_control_groups(config.control_groups);
    crate::strategic_markers::set_prefs(config.markers);
}

impl App {
    /// The one way a match arrives: session toggles carry over from the
    /// old game, and the frame profile and the session's input start clean.
    fn install(&mut self, fresh: Game, how: Install) {
        self.game = keep_flags(fresh, &self.game);
        // Timing and failures belong to the match they were counted for.
        self.background = background_save::Schedule::default();
        self.game.clock.paused = how.paused;
        if self.game.net_role().is_some() {
            // A LAN match runs in real time with no debug overlay.
            self.game.clock.speed = 1.0;
            self.game.presentation.overlay = false;
        }
        if let Some(link) = how.net {
            self.net = Some(link);
        }
        self.performance.reset();
        self.input.reset_session();
        if let Some(soundtrack) = &mut self.soundtrack {
            soundtrack.new_match();
        }
    }

    /// Keeps the ticket of the seat this client plays while it can still be
    /// taken back, and drops it once it cannot. A rejoin in progress leaves
    /// it as it is.
    fn keep_ticket(&mut self, now: std::time::Duration) {
        let Some(link) = &self.net else {
            return;
        };
        let state = &self.game.state;
        let playing =
            state.result().is_none() && state.accepts_commands(self.game.presentation.human);
        if !playing {
            self.ticket.clear();
        } else if let Some(ticket) = link.ticket(&self.game) {
            self.ticket.keep(ticket, now);
        }
    }

    /// Swaps in the match a rejoin restored, keeping the camera where the
    /// player left it and the link that restored it.
    fn rejoin(&mut self, mut fresh: Game) {
        std::mem::swap(
            &mut fresh.presentation.camera,
            &mut self.game.presentation.camera,
        );
        let paused = self.game.clock.paused;
        self.install(fresh, Install { paused, net: None });
    }

    /// Saves the settings, sending the ones that follow the player to
    /// iCloud first, so a failed write here still reaches the other devices.
    /// A failed write reaches the player through [`Self::report_settings`].
    fn save_settings(&mut self) {
        self.settings_sync.push(&self.config);
        self.settings_writer.save(&self.config);
    }

    /// Whether the frame loop may drop to the idle rate: the screen holds
    /// still, the player has left it alone, and no LAN link needs a timely
    /// pump.
    fn idle(&self, screen: &Screen, held: bool) -> bool {
        self.net.is_none()
            && self.lingering.is_none()
            && self.quiet.quiet(self.clock.elapsed())
            && screen.still(&self.game, held, render::reduced_motion())
    }

    /// Sleeps until the frame asked to span `interval` refreshes may
    /// present, where the platform presents faster than asked.
    fn hold_frame(&mut self, interval: u32, uncapped: bool) {
        if !crate::pacing::Fallback::WATCHED || uncapped {
            return;
        }
        // Submit the frame's draws before sleeping, so only the swap follows
        // the wake and the half-refresh margin isn't spent on submission.
        set_default_camera();
        let now = self.clock.elapsed();
        if let Some(wake) = self
            .fallback
            .wake(interval, self.refresh, self.frame_began, now)
        {
            // std sleeps on a high-resolution timer from Windows 10 1803;
            // older Windows rounds a sleep up to its 15.6 ms tick, past the
            // half refresh a frame wakes early by.
            std::thread::sleep(wake.saturating_sub(now));
        }
    }

    /// Starts timing a frame once the last, asked to span `interval`
    /// refreshes, has presented.
    fn begin_frame(&mut self, interval: u32) {
        if !crate::pacing::Fallback::WATCHED {
            return;
        }
        let began = self.clock.elapsed();
        self.fallback.observe(crate::pacing::Frame {
            took: began.saturating_sub(self.frame_began),
            interval,
            refresh: self.refresh,
            hidden: input::reported_minimized() == Some(true),
        });
        self.frame_began = began;
    }

    /// The refresh whose frame rates Settings offers. An automation shell
    /// assumes a 60 Hz display, so its walks read the same on every
    /// machine.
    fn offered_refresh(&self) -> Option<crate::pacing::Refresh> {
        if self.args.automation {
            crate::pacing::Refresh::from_hz(60.0)
        } else {
            self.refresh
        }
    }

    /// Tells the player a settings write failed, once per failure.
    fn report_settings(&mut self) {
        if let Some(error) = self.settings_writer.failure() {
            self.notify_failure("Could not save settings", error);
        }
    }

    /// Takes in settings changed on the player's other devices. Only Home
    /// calls this: there no match runs, so no changed setting can reach one.
    fn pull_settings(&mut self) {
        if self.settings_sync.pull(&mut self.config) {
            apply_presentation(&self.config);
            self.settings_writer.save(&self.config);
        }
    }

    /// Tells the player what failed and leaves the cause on stderr for a
    /// report: raw error chains mean nothing to a player.
    fn notify_failure(&mut self, what: &str, cause: impl std::fmt::Display) {
        eprintln!("{what}: {cause}");
        self.notify(what, true);
    }

    fn notify(&mut self, text: impl Into<String>, danger: bool) {
        self.notices.push(Notice {
            text: text.into(),
            danger,
        });
    }

    /// Reports why a LAN match ended and leaves it through the ordinary
    /// leave save, which keeps a replay, or a host's resumable LAN save
    /// while the match is undecided.
    fn end_network_match(&mut self, end: crate::netplay::End, screen: Screen) -> Screen {
        self.notify(end.notice(), true);
        // The match stays behind the menus; its network line no longer
        // holds.
        self.game.presentation.net_notice = None;
        if end == crate::netplay::End::HostLost {
            // The host may come back: the ticket stays for Home to offer.
            self.net = None;
        } else {
            self.ticket.clear();
        }
        if let Screen::Busy(mut busy) = screen {
            // A save in flight finishes first, then the match is left.
            busy.request_leave();
            return Screen::Busy(busy);
        }
        self.persistence_screen(
            persistence::Intent::Leave(screens::pause::LeaveVerb::MainMenu),
            screen,
        )
    }
}

/// A message for the player, shown on whatever screen is up when the
/// frame delivers it.
struct Notice {
    text: String,
    /// A complaint rather than a confirmation.
    danger: bool,
}

/// How a freshly built match arrives.
struct Install {
    /// Whether it opens paused.
    paused: bool,
    /// The link carrying a new LAN match. A rejoin keeps the link already
    /// running.
    net: Option<crate::netplay::Link>,
}

impl Install {
    /// A match on this machine.
    fn local(paused: bool) -> Self {
        Self { paused, net: None }
    }
}

/// Carries session-level toggles (pause/speed/overlay) onto a fresh game.
fn keep_flags(mut fresh: Game, old: &Game) -> Game {
    fresh.clock.paused = old.clock.paused;
    fresh.clock.speed = old.clock.speed;
    fresh.presentation.overlay = old.presentation.overlay;
    fresh.crash_dumps.clone_from(&old.crash_dumps);
    fresh
}

/// Consecutive presented frames that began and ended in live play.
fn next_live_streak(streak: u8, began_playing: bool, ended_playing: bool) -> u8 {
    if began_playing && ended_playing {
        streak.saturating_add(1)
    } else {
        0
    }
}

/// This pass's hardware input. Macroquad reports a frame's key presses until
/// the frame is presented, so a rerun pass inside the same frame must not read
/// them again: the screen a key opened would receive that key too.
fn hardware_events(poll_hardware: bool, poll: impl FnOnce() -> Vec<RawEvent>) -> Vec<RawEvent> {
    if poll_hardware { poll() } else { Vec::new() }
}

/// Clears the frame for a full-screen page.
fn page_backdrop() {
    clear_background(theme::PAGE);
}

/// Draws the running match behind a menu raised over it: the battlefield
/// dimmed, without its chrome, whose text would fight the menu's.
fn match_backdrop(app: &App) {
    render::draw_world(&app.game.view(), &app.sprites, &app.input);
    draw_rectangle(0.0, 0.0, screen_width(), screen_height(), theme::MATCH_VEIL);
}

#[cfg(test)]
mod tests;
