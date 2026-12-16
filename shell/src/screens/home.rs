//! The front door: Continue, Play, Join match, Saves & replays, Tutorial,
//! Roster, Settings, About, Quit. Windowless update; every row's session verb executes in the
//! caller.

use crate::game::SoundKind;
use crate::menu::{Answer, Label, Menu};
use aftermine_protocol::RawEvent;
use macroquad::prelude::{DrawTextureParams, Vec2, WHITE, draw_text, draw_texture_ex, vec2};

/// What a Home frame decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Out {
    /// Still at the door.
    Stay,
    /// Take back a seat in a running LAN match.
    Rejoin,
    /// Resume the match left since the last finished one.
    Continue,
    /// Open the New Match wizard.
    Play,
    /// Ask for a LAN host to join.
    Join,
    /// Open Basic Training's lesson list.
    Tutorial,
    /// Open the saves and replays shelf.
    Replays,
    /// Open the codex: every machine and works, with figures.
    Roster,
    /// Open settings.
    Settings,
    /// Open the About page: the build, the privacy policy and the licenses.
    About,
    /// Leave the process.
    Quit,
    /// Fetch the files found missing from the Aftermine folder again.
    BringBackMissing,
    /// Delete the files found missing from the Aftermine folder everywhere.
    DeleteMissing,
}

/// The question about files missing from the Aftermine folder.
struct MissingQuestion {
    names: Vec<String>,
    subtitle: String,
    menu: Menu<bool>,
    /// How long it has been up, in seconds. It can appear at any moment, so
    /// presses aimed at Home's rows must not land on its answers.
    age: f32,
}

/// How long the question ignores input after it appears, in seconds.
const QUESTION_GRACE: f32 = 1.0;

/// A missing file, from its record name: a folder, then the file's name.
/// The saves folder holds the game's named saves, `save-` or `lan-` then
/// the tick and the unix second it was saved; the replays folder holds
/// replays under whatever name the player gave the file.
enum Missing<'a> {
    Save { lan: bool, saved: u64 },
    OtherSave(&'a str),
    Replay(&'a str),
}

impl<'a> Missing<'a> {
    fn of(name: &'a str) -> Self {
        let (folder, file) = name.split_once('/').unwrap_or(("", name));
        if folder == "replays" {
            return Self::Replay(file);
        }
        let named = |prefix: &str| {
            file.strip_prefix(prefix)?
                .strip_suffix(".amsave")?
                .split('-')
                .nth(1)?
                .parse::<u64>()
                .ok()
        };
        match (named("save-"), named("lan-")) {
            (Some(saved), _) => Self::Save { lan: false, saved },
            (None, Some(saved)) => Self::Save { lan: true, saved },
            (None, None) => Self::OtherSave(file),
        }
    }

    /// What the question calls it, as of `now` in unix seconds.
    fn described(&self, now: u64) -> String {
        match self {
            Self::Save { lan, saved } => format!(
                "A {}save from {}",
                if *lan { "LAN " } else { "" },
                crate::saves::saved_ago(*saved, now)
            ),
            Self::OtherSave(file) => format!("The save {file}"),
            Self::Replay(file) => format!("The replay {file}"),
        }
    }
}

/// What the question says is missing from the Aftermine folder: the one
/// file by its kind and when it was saved, or by its file name, else how
/// many of which kinds.
fn missing_subtitle(names: &[String], now: u64) -> String {
    if let [name] = names {
        return format!(
            "{} is missing from the Aftermine folder",
            Missing::of(name).described(now)
        );
    }
    let replays = names
        .iter()
        .filter(|name| matches!(Missing::of(name), Missing::Replay(_)))
        .count();
    let kinds = if replays == 0 {
        "saves"
    } else if replays == names.len() {
        "replays"
    } else {
        "saves and replays"
    };
    format!(
        "{} {kinds} are missing from the Aftermine folder",
        names.len()
    )
}

impl MissingQuestion {
    /// Bringing them back sits first and preselected: a mistaken press
    /// deletes nothing.
    fn new(names: Vec<String>, now: u64) -> Self {
        let subtitle = missing_subtitle(&names, now);
        let back = if names.len() == 1 {
            "Bring it back"
        } else {
            "Bring them back"
        };
        Self {
            names,
            subtitle,
            menu: Menu::rows(
                "DELETE EVERYWHERE?",
                [
                    (Label::from(back), false),
                    (Label::from("Delete everywhere"), true),
                ],
            ),
            age: 0.0,
        }
    }
}

/// The tagline under the title.
const SUBTITLE: &str = "Machines eating a dead world";

/// The Home screen: its menu and the verb behind each row.
pub struct HomeScreen {
    /// The rows, each standing for its verb, so a conditional row
    /// (Rejoin, Continue) cannot shift its neighbours onto the wrong
    /// verb.
    pub menu: Menu<Out>,
    pub(crate) catalog_ready: bool,
    /// Whether the player put the cursor where it is, by moving it or by
    /// coming back to the row they left from. Until then, the first scan's
    /// Continue takes it.
    placed: bool,
    /// The row offering a LAN seat back, once its host confirmed it waits.
    rejoin: Option<String>,
    missing: Option<MissingQuestion>,
}

impl HomeScreen {
    /// Builds the door without Continue until the save scan reports a match
    /// to resume.
    pub fn open() -> Self {
        Self::with_resumable(false)
    }

    /// Builds the door on the way back from the screen `row` opened, with
    /// the cursor on that row.
    pub(crate) fn returning_to(row: Out) -> Self {
        let mut home = Self::open();
        home.menu.select_where(|out| *out == row);
        home.placed = true;
        home
    }

    /// Takes the save scan's answer. The first one puts the cursor on
    /// Continue, where a match can be resumed and the player hasn't placed
    /// it; a later one keeps the cursor on its row.
    pub(crate) fn set_catalog(&mut self, resumable: bool) {
        let first = !self.catalog_ready && !self.placed;
        self.rebuild(resumable);
        if first {
            self.menu.select_where(|row| *row == Out::Continue);
        }
        self.catalog_ready = true;
    }

    /// Rebuilds the rows, keeping the cursor on its row.
    fn rebuild(&mut self, resumable: bool) {
        let selected = self.menu.value().copied();
        let mut fresh = Self::with_resumable(resumable).with_rejoin(self.rejoin.take());
        fresh.missing = self.missing.take();
        if let Some(selected) = selected {
            fresh.menu.select_where(|row| *row == selected);
        }
        fresh.catalog_ready = self.catalog_ready;
        fresh.placed = self.placed;
        *self = fresh;
    }

    /// Offers a LAN seat back under `label`, or stops offering one.
    pub(crate) fn set_rejoin(&mut self, label: Option<String>) {
        if self.rejoin == label {
            return;
        }
        let resumable = self.resumable();
        self.rejoin = label;
        self.rebuild(resumable);
    }

    pub(crate) fn resumable(&self) -> bool {
        self.menu
            .lines()
            .iter()
            .any(|line| matches!(line, crate::menu::Line::Row(_, Out::Continue)))
    }

    fn with_rejoin(mut self, label: Option<String>) -> Self {
        if let Some(label) = &label {
            let mut lines = vec![crate::menu::Line::Row(
                Label::Text(label.clone()),
                Out::Rejoin,
            )];
            lines.extend_from_slice(self.menu.lines());
            self.menu = Menu::new("AFTERMINE", lines);
            self.menu.heading = crate::menu::Heading::Wordmark;
            // A host's name and a map's together outgrow the usual row.
            self.menu.wide = true;
        }
        self.rejoin = label;
        self
    }

    /// Builds the door with resumability decided by the caller (tests).
    pub fn with_resumable(resumable: bool) -> Self {
        Self::build(resumable, crate::platform::PLATFORM.desktop())
    }

    /// Quit is left out where the platform, not the app, closes apps.
    fn build(resumable: bool, quit: bool) -> Self {
        let rows = resumable
            .then_some(("Continue", Out::Continue))
            .into_iter()
            .chain([
                ("Play", Out::Play),
                ("Join match", Out::Join),
                ("Saves & replays", Out::Replays),
                ("Tutorial", Out::Tutorial),
                ("Roster", Out::Roster),
                ("Settings", Out::Settings),
                ("About", Out::About),
            ])
            .chain(quit.then_some(("Quit", Out::Quit)))
            .map(|(label, out)| (Label::from(label), out));
        let mut menu = Menu::rows("AFTERMINE", rows);
        menu.heading = crate::menu::Heading::Wordmark;
        Self {
            menu,
            catalog_ready: false,
            placed: false,
            rejoin: None,
            missing: None,
        }
    }

    /// Asks about `names`, the files now missing from the Aftermine folder,
    /// or stops asking once there are none. `now` is the time in unix
    /// seconds, to say when a missing save was saved.
    pub(crate) fn set_missing(&mut self, names: Vec<String>, now: u64) {
        if names.is_empty() {
            self.missing = None;
        } else if self
            .missing
            .as_ref()
            .is_none_or(|asked| asked.names != names)
        {
            self.missing = Some(MissingQuestion::new(names, now));
        }
    }

    /// Lets `seconds` pass for the question, if it is up.
    pub(crate) fn age_question(&mut self, seconds: f32) {
        if let Some(asked) = &mut self.missing {
            asked.age += seconds;
        }
    }

    /// The files the question just answered was about.
    pub(crate) fn take_missing(&mut self) -> Vec<String> {
        self.missing
            .take()
            .map_or_else(Vec::new, |asked| asked.names)
    }

    /// The debug protocol's stable mode name.
    pub(crate) fn mode_name(&self) -> &'static str {
        if self.missing.is_some() {
            "confirm_missing"
        } else {
            "home"
        }
    }

    /// What automation reads: the question while it is up, else the rows.
    pub(crate) fn view(&self) -> crate::menu::MenuView {
        self.missing
            .as_ref()
            .map_or_else(|| self.menu.view(), |asked| asked.menu.view())
    }

    /// Applies a frame's events.
    pub fn update(
        &mut self,
        events: &[RawEvent],
        mouse: &mut Vec2,
        sounds: &mut Vec<(SoundKind, Option<Vec2>)>,
    ) -> Out {
        if let Some(asked) = &mut self.missing {
            if asked.age < QUESTION_GRACE {
                return Out::Stay;
            }
            let escaped = crate::nav::escaped(events);
            return match asked.menu.answer(events, mouse, escaped, sounds) {
                Some(Answer::Picked(true)) => Out::DeleteMissing,
                Some(_) => Out::BringBackMissing,
                None => Out::Stay,
            };
        }
        self.fit();
        let cursor = self.menu.selected;
        let choice = self.menu.handle(events, mouse);
        self.placed |= self.menu.selected != cursor;
        let Some(choice) = choice else {
            return Out::Stay;
        };
        sounds.push((SoundKind::Click, None));
        choice.value
    }

    /// Sizes and places the list for the window: left of center, clear of
    /// the fighting behind it.
    fn fit(&mut self) {
        self.menu.growth = growth(crate::render::viewport());
        let s = crate::render::ui_scale() * self.menu.growth;
        self.menu.shift_left(LIST_SHIFT, 32.0 * s);
    }

    /// Draws the door, with the build in the bottom left corner where a
    /// bug report can quote it, clear of the minimap behind the veil and
    /// below the footer's key help.
    pub fn draw(&mut self, sprites: &crate::assets::Sprites) {
        if let Some(asked) = &self.missing {
            asked.menu.draw(sprites, &asked.subtitle);
            return;
        }
        self.fit();
        self.menu.draw(sprites, SUBTITLE);
        let ui = crate::render::ui_scale();
        let s = ui * self.menu.growth;
        let view = crate::render::viewport();
        let left = self.menu.rows_left();
        let baseline = view.y * WORDMARK_BASELINE;
        let wordmark = sprites.wordmark();
        let width = (WORDMARK_WIDTH * s).min(view.x * WORDMARK_MAX_SHARE);
        let height = width * wordmark.height() / wordmark.width();
        draw_texture_ex(
            wordmark,
            left,
            baseline - height,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(width, height)),
                ..Default::default()
            },
        );
        draw_text(
            SUBTITLE,
            left,
            baseline + 34.0 * s,
            crate::theme::Type::Body.at(s),
            crate::theme::TEXT_SECONDARY,
        );
        let origin = version_origin(view, ui, crate::platform::PLATFORM.touch_only());
        draw_text(
            version_label(),
            origin.x,
            origin.y,
            crate::theme::Type::Small.at(ui),
            crate::theme::TEXT_SECONDARY,
        );
    }
}

/// How far left of center the list sits, as a share of the window.
const LIST_SHIFT: f32 = 0.28;
/// Where the wordmark's foot sits, as a share of the window's height.
const WORDMARK_BASELINE: f32 = 0.28;
/// The wordmark's width in logical pixels at interface scale one.
const WORDMARK_WIDTH: f32 = 620.0;
/// The most of the window's width the wordmark may take.
const WORDMARK_MAX_SHARE: f32 = 0.62;

/// How much Home grows on a window larger than the 1440 by 900 it is laid out
/// for. It takes a little over half the extra room, so it stays in proportion
/// to the match behind it without filling a large monitor.
fn growth(view: Vec2) -> f32 {
    let room = (view.x / 1440.0).min(view.y / 900.0).clamp(1.0, 2.0);
    1.0 + (room - 1.0) * 0.6
}

/// The running build as Home shows it.
/// Where the version label's baseline starts, in the bottom-left corner.
/// A touch-only build lifts it and holds its descenders clear of the
/// rounded display corner.
fn version_origin(view: Vec2, ui: f32, touch_only: bool) -> Vec2 {
    if !touch_only {
        return vec2(12.0 * ui, view.y - 8.0 * ui);
    }
    let rise = 16.0 * ui;
    let descent = crate::theme::Type::Small.at(ui) * 0.25;
    let x = (12.0 * ui).max(crate::layout::corner_clearance(rise - descent));
    vec2(x, view.y - rise)
}

fn version_label() -> &'static str {
    static LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LABEL.get_or_init(|| describe_build(&crate::build_identity()))
}

/// The package version and the short commit it was built from, marked
/// when the build had local changes. A source archive has no commit.
fn describe_build(build: &aftermine_kit::build::BuildIdentity) -> String {
    if build.revision == "unknown" {
        return format!("v{}", build.version);
    }
    let commit: String = build.revision.chars().take(7).collect();
    let dirty = if build.dirty == "true" { "-dirty" } else { "" };
    format!("v{} ({commit}{dirty})", build.version)
}

#[cfg(test)]
mod tests;
