//! Where the in-game HUD chrome sits this frame.
//!
//! The HUD layout pass (`render::hud`) computes a [`LayoutModel`] before
//! input and publishes it on the `Game`; hit-testing reads that model and
//! drawing consumes the same pass, so they never keep separate geometry
//! that could disagree.

use crate::numeric;
use crate::panel::CardAction;
use macroquad::prelude::{Rect, Vec2};

/// Where the persistent HUD chrome sits, in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutModel {
    /// Read-only performance panel; pointer presses must not reach the map.
    pub performance: Rect,
    /// Height of the top status bar.
    pub top_bar_h: f32,
    /// Top edge of the bottom panel band; the band runs to the window
    /// bottom. `f32::INFINITY` when no panel is shown.
    pub panel_top: f32,
    /// Right edge of the bottom panel band — the band hugs its content
    /// instead of spanning the window, so clicks past it reach the
    /// world. Zero when no panel is shown.
    pub panel_right: f32,
    /// Actual information and action regions; their open notch belongs to the world.
    pub panel_regions: [Rect; 2],
    /// The orders dock on the left edge (production ghosts / order
    /// chips); zero-sized when the queue is empty.
    pub orders: Rect,
    /// The minimap rectangle.
    pub minimap: Rect,
    /// The idle-worker badge in the top bar; zero-sized when nobody
    /// idles. Clicking it cycles idle harvesters.
    pub idle_badge: Rect,
    /// The under-attack badge beside it; zero-sized without a recent
    /// alert. Clicking it jumps the camera to the last alert.
    pub alert_badge: Rect,
    /// The control-group column's plate while it shows; its gaps are
    /// chrome too, so a near miss never reaches the world.
    pub group_column: Rect,
    /// The column's slots, by group; `None` while it is hidden.
    pub group_slots: [Option<(Rect, GroupSlot)>; crate::action::CONTROL_GROUPS],
    /// The army strip's plate on top of the minimap; zero-sized while it
    /// is hidden.
    pub army_strip: Rect,
    /// The strip's buttons, the whole army first; `None` while hidden.
    pub army_buttons: [Option<(Rect, ArmyReach)>; 2],
    /// The menu button at the top bar's right edge; it opens the pause
    /// menu. Zero-sized while spectating.
    pub menu_button: Rect,
    /// The pause button left of the menu button, or in its place on Apple
    /// TV; it toggles pause like the pause key. Zero-sized while
    /// spectating.
    pub pause_button: Rect,
    /// Persistent armed-command ribbon. It is chrome even away from
    /// the command band, and only its buttons act: a press on its words
    /// does nothing.
    pub mode_ribbon: Rect,
    /// The strike ribbon's buttons that shrink and grow the salvo.
    pub salvo_less: Rect,
    pub salvo_more: Rect,
    /// The patrol ribbon's Start, which sends the route once it has a
    /// point.
    pub patrol_start: Rect,
    /// The ribbon's cross, which cancels the mode but keeps the selection.
    pub ribbon_cancel: Rect,
    /// The QUEUE toggle beside the ribbon, on touch-only builds.
    pub queue_toggle: Rect,
    /// The queue flag under the top bar while orders queue: its rule and
    /// its tab. They take no press, but swallow one so nothing lands on the
    /// world they hide.
    pub queue_flag: [Rect; 2],
    /// The touch ghost's check mark, which builds it; zero-sized without
    /// a ghost.
    pub ghost_confirm: Rect,
    /// The touch ghost's cross, which folds a row back or gives the
    /// building back to the palette.
    pub ghost_cancel: Rect,
    /// The touch ghost's row handle.
    pub ghost_handle: Rect,
    /// The info box title row's select-all button; zero-sized while there
    /// is none.
    pub select_all: (Rect, CardAction),
    /// Mixed-selection roster filters, separate from command cards.
    pub roster_slots: [(Rect, CardAction); crate::panel::MAX_ROSTER],
    /// How many roster filters are live this frame.
    pub roster_count: usize,
    /// Command cards: rect plus the action a click performs — the
    /// renderer lays them out, hit-testing replays them verbatim.
    pub cards: [(Rect, CardAction); crate::panel::MAX_CARDS],
    /// How many cards are live this frame.
    pub card_count: usize,
    /// Queue thumbnails (production or orders), same contract.
    pub queue_slots: [(Rect, CardAction); DOCK_SLOTS],
    /// How many queue slots are live this frame.
    pub queue_count: usize,
    /// The Stop button above the dock; zero-sized while there is none.
    pub queue_stop: (Rect, CardAction),
    /// The drone column beside the orders dock; zero-sized while there
    /// is none.
    pub drones: Rect,
    /// Its chips, same contract as the queue's.
    pub drone_slots: [(Rect, CardAction); DOCK_SLOTS],
    /// How many drone chips are live this frame.
    pub drone_count: usize,
}

impl Default for LayoutModel {
    fn default() -> Self {
        Self {
            performance: Rect::new(0.0, 0.0, 0.0, 0.0),
            top_bar_h: 0.0,
            panel_top: f32::INFINITY,
            panel_right: 0.0,
            panel_regions: [Rect::new(0.0, 0.0, 0.0, 0.0); 2],
            orders: Rect::new(0.0, 0.0, 0.0, 0.0),
            minimap: Rect::new(0.0, 0.0, 0.0, 0.0),
            idle_badge: Rect::new(0.0, 0.0, 0.0, 0.0),
            alert_badge: Rect::new(0.0, 0.0, 0.0, 0.0),
            group_column: Rect::new(0.0, 0.0, 0.0, 0.0),
            group_slots: [None; crate::action::CONTROL_GROUPS],
            army_strip: Rect::new(0.0, 0.0, 0.0, 0.0),
            army_buttons: [None; 2],
            menu_button: Rect::new(0.0, 0.0, 0.0, 0.0),
            pause_button: Rect::new(0.0, 0.0, 0.0, 0.0),
            mode_ribbon: Rect::new(0.0, 0.0, 0.0, 0.0),
            salvo_less: Rect::new(0.0, 0.0, 0.0, 0.0),
            salvo_more: Rect::new(0.0, 0.0, 0.0, 0.0),
            patrol_start: Rect::new(0.0, 0.0, 0.0, 0.0),
            ribbon_cancel: Rect::new(0.0, 0.0, 0.0, 0.0),
            queue_toggle: Rect::new(0.0, 0.0, 0.0, 0.0),
            queue_flag: [Rect::new(0.0, 0.0, 0.0, 0.0); 2],
            ghost_confirm: Rect::new(0.0, 0.0, 0.0, 0.0),
            ghost_cancel: Rect::new(0.0, 0.0, 0.0, 0.0),
            ghost_handle: Rect::new(0.0, 0.0, 0.0, 0.0),
            select_all: (Rect::new(0.0, 0.0, 0.0, 0.0), CardAction::None),
            roster_slots: [(Rect::new(0.0, 0.0, 0.0, 0.0), CardAction::None);
                crate::panel::MAX_ROSTER],
            roster_count: 0,
            cards: [(Rect::new(0.0, 0.0, 0.0, 0.0), CardAction::None); crate::panel::MAX_CARDS],
            card_count: 0,
            queue_slots: [(Rect::new(0.0, 0.0, 0.0, 0.0), CardAction::None); DOCK_SLOTS],
            queue_count: 0,
            queue_stop: (Rect::new(0.0, 0.0, 0.0, 0.0), CardAction::None),
            drones: Rect::new(0.0, 0.0, 0.0, 0.0),
            drone_slots: [(Rect::new(0.0, 0.0, 0.0, 0.0), CardAction::None); DOCK_SLOTS],
            drone_count: 0,
        }
    }
}

/// The most entries the orders dock and the drone column show; the
/// dock counts the rest under its chips.
pub(crate) const DOCK_SLOTS: usize = 16;

/// Top-bar height in logical px at 1x scale, read by both hit-testing
/// and drawing.
pub const TOP_BAR_H: f32 = 40.0;

/// The touch ghost's controls, each one fingertip square.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GhostControls {
    pub(crate) confirm: Rect,
    pub(crate) cancel: Rect,
    /// Zero-sized when the ghost lays no rows.
    pub(crate) handle: Rect,
}

/// Where the touch ghost's controls hang beside its `footprint`: the cross
/// and the check mark side by side below it, or above it when the window's
/// foot, the bottom `chrome`, or a row pulled downward (`row_down`) is in
/// the way, kept inside the window, and the row handle centered on
/// `handle`.
pub(crate) fn ghost_controls(
    footprint: Rect,
    handle: Option<Vec2>,
    row_down: bool,
    chrome: &[Rect],
    viewport: Vec2,
    ui: f32,
) -> GhostControls {
    let size = MIN_TOUCH_TARGET * ui;
    let gap = 8.0 * ui;
    let pair = size * 2.0 + gap;
    let x = (footprint.center().x - pair * 0.5)
        .min(viewport.x - pair - gap)
        .max(gap);
    let top = TOP_BAR_H * ui + gap;
    let (above, under) = (footprint.y - gap - size, footprint.bottom() + gap);
    let pair_under = Rect::new(x, under, pair, size);
    let fits_under = under + size <= viewport.y - gap
        && !chrome
            .iter()
            .any(|rect| rect.w > 0.0 && rect.overlaps(&pair_under));
    let fits_above = above >= top;
    let y = if fits_under && (!row_down || !fits_above) {
        under
    } else {
        above.max(top)
    };
    GhostControls {
        cancel: Rect::new(x, y, size, size),
        confirm: Rect::new(x + size + gap, y, size, size),
        handle: handle.map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |center| {
            Rect::new(center.x - size * 0.5, center.y - size * 0.5, size, size)
        }),
    }
}

use crate::theme::MIN_TOUCH_TARGET;

/// Pads a hit rect out to the minimum touch target, centered. Touch
/// paths hit-test through this so small chrome stays tappable; mouse
/// paths keep the exact drawn rect.
pub fn touch_pad(rect: Rect, ui: f32) -> Rect {
    let min = MIN_TOUCH_TARGET * ui;
    let grow_w = (min - rect.w).max(0.0);
    let grow_h = (min - rect.h).max(0.0);
    Rect::new(
        rect.x - grow_w * 0.5,
        rect.y - grow_h * 0.5,
        rect.w + grow_w,
        rect.h + grow_h,
    )
}

/// The radius, in points, of a circle the roundest iPad display corner
/// fits inside: the iPad mini's, measured from its simulator's display
/// mask. Other iPads round less. iPadOS safe areas leave the corners out,
/// so touch-only builds hold corner chrome clear of this circle.
const DISPLAY_CORNER_RADIUS: f32 = 52.0;

/// How far from the side edge content `depth` points in from the top or
/// bottom edge must sit to clear a rounded display corner; zero once
/// `depth` is past the corner.
pub(crate) fn corner_clearance(depth: f32) -> f32 {
    let r = DISPLAY_CORNER_RADIUS;
    if depth >= r {
        return 0.0;
    }
    let rise = r - depth.max(0.0);
    r - (r * r - rise * rise).sqrt()
}

/// The margin from both edges at which a rect tucked into a display
/// corner clears its rounding: where the curve crosses the diagonal.
pub(crate) fn corner_margin() -> f32 {
    DISPLAY_CORNER_RADIUS * (1.0 - std::f32::consts::FRAC_1_SQRT_2)
}

/// How much further a touch-only build holds the top bar's left group
/// in from the rounded corner.
const TOUCH_LEFT_INSET: f32 = 6.0;

/// The top bar's menu button: a badge-height square held off the right
/// edge, inside the bar so its padded touch target stays mostly chrome.
/// A touch-only build holds it clear of the rounded display corner.
pub fn menu_button_rect(viewport_w: f32, ui: f32, touch_only: bool) -> Rect {
    let size = 34.0 * ui;
    let top = 3.0 * ui;
    let margin = if touch_only {
        (8.0 * ui).max(corner_clearance(top))
    } else {
        8.0 * ui
    };
    Rect::new(viewport_w - size - margin, top, size, size)
}

/// The top bar's measured text widths, in window pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct TopBarText {
    /// The scrap count.
    pub scrap: f32,
    /// The passive income line.
    pub passive: f32,
    /// The UNITS label.
    pub units_label: f32,
    /// The unit count.
    pub units: f32,
    /// The idle badge's text, while any harvester idles.
    pub idle: Option<f32>,
    /// The under-attack badge's text, while an alert is recent.
    pub alert: Option<f32>,
    /// The clock, speed, or PAUSED status.
    pub status: f32,
}

/// Where everything in the top bar sits, in window pixels. Text entries
/// are left edges; badges are their drawn rects (zero when absent).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TopBar {
    pub scrap_label_x: f32,
    pub scrap_x: f32,
    pub passive_x: f32,
    pub units_x: f32,
    pub count_x: f32,
    pub idle_badge: Rect,
    pub alert_badge: Rect,
    /// The menu button; zero-sized on Apple TV, which never shows it.
    pub menu_button: Rect,
    /// The menu button's twin to its left, which pauses and plays. On
    /// Apple TV it takes the menu button's place at the right edge.
    pub pause_button: Rect,
    pub status_x: f32,
    /// The span the FPS readout may use: from the left group's end to
    /// the status's start.
    pub status_space: (f32, f32),
}

/// Lays out the top bar from measured text: the bank, income, and unit
/// count run left to right from fixed minimums, the idle and alert badges
/// follow them, and the status hangs off the pause button, which sits
/// beside the menu button at the right. Apple TV's HUD always stands in pad
/// mode, which hides the menu button, so there the pause button takes its
/// place. Elsewhere the pause button keeps its own, so switching between a
/// controller and a mouse or finger moves nothing.
pub(crate) fn top_bar(
    viewport_w: f32,
    ui: f32,
    platform: crate::platform::Platform,
    text: TopBarText,
) -> TopBar {
    let touch_only = platform.touch_only();
    let inset = if touch_only { TOUCH_LEFT_INSET } else { 0.0 } * ui;
    let scrap_label_x = 12.0 * ui + inset;
    let scrap_x = 70.0 * ui + inset;
    let passive_x = (scrap_x + text.scrap + 16.0 * ui).max(151.0 * ui + inset);
    let units_x = (passive_x + text.passive + 16.0 * ui).max(284.0 * ui + inset);
    let count_x = units_x + (text.units_label + 12.0 * ui).max(60.0 * ui);
    let badge = |x: f32, width: f32| Rect::new(x, 3.0 * ui, width + 18.0 * ui, 34.0 * ui);
    let badges_x = count_x + (text.units + 20.0 * ui).max(45.0 * ui);
    let idle_badge = text.idle.map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |width| {
        badge(badges_x, width)
    });
    let alert_x = if idle_badge.w > 0.0 {
        idle_badge.x + idle_badge.w + 8.0 * ui
    } else {
        badges_x
    };
    let alert_badge = text
        .alert
        .map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |width| badge(alert_x, width));
    let corner = menu_button_rect(viewport_w, ui, touch_only);
    let (menu_button, pause_button) = if platform == crate::platform::Platform::Tv {
        (Rect::new(0.0, 0.0, 0.0, 0.0), corner)
    } else {
        // Far enough apart that the two fingertip targets meet without
        // overlapping.
        let gap = (MIN_TOUCH_TARGET * ui - corner.w).max(8.0 * ui);
        let pause = Rect::new(corner.x - gap - corner.w, corner.y, corner.w, corner.h);
        (corner, pause)
    };
    let status_x = pause_button.x - 12.0 * ui - text.status;
    let occupied_right = (count_x + text.units)
        .max(idle_badge.x + idle_badge.w)
        .max(alert_badge.x + alert_badge.w);
    TopBar {
        scrap_label_x,
        scrap_x,
        passive_x,
        units_x,
        count_x,
        idle_badge,
        alert_badge,
        menu_button,
        pause_button,
        status_x,
        status_space: (occupied_right, status_x),
    }
}

/// Which part of the viewer's army an army strip button selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmyReach {
    /// Every army unit, wherever it stands.
    All,
    /// The army units inside the camera's view.
    InView,
}

impl ArmyReach {
    /// The action the button shares with its key.
    pub fn action(self) -> crate::action::Action {
        match self {
            Self::All => crate::action::Action::SelectArmy,
            Self::InView => crate::action::Action::SelectArmyInView,
        }
    }
}

/// Where the army strip sits: a plate along the top of the minimap with a
/// wide button for the whole army and a square one for the army in view.
/// The square takes a group slot's size and the column's right-hand slot
/// position, so it lines up under the column. A minimap too narrow for the
/// wide button's label lets the plate reach further left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ArmyStrip {
    pub plate: Rect,
    pub all: Rect,
    pub in_view: Rect,
}

/// Lays out the army strip over `minimap`. None when the minimap is hidden
/// or the strip would reach under the top bar.
pub(crate) fn army_strip(ui: f32, touch_only: bool, minimap: Rect) -> Option<ArmyStrip> {
    if minimap.w <= 0.0 {
        return None;
    }
    let side = if touch_only { MIN_TOUCH_TARGET } else { 40.0 } * ui;
    let (gap, pad) = (4.0 * ui, 8.0 * ui);
    let (w, h) = (
        minimap.w.max(3.0 * side + gap + 2.0 * pad),
        side + 2.0 * pad,
    );
    let plate = Rect::new(minimap.x + minimap.w - w, minimap.y - 8.0 * ui - h, w, h);
    if plate.y < (TOP_BAR_H + 8.0) * ui {
        return None;
    }
    let in_view = Rect::new(plate.x + plate.w - pad - side, plate.y + pad, side, side);
    let all = Rect::new(
        plate.x + pad,
        in_view.y,
        in_view.x - gap - plate.x - pad,
        side,
    );
    Some(ArmyStrip {
        plate,
        all,
        in_view,
    })
}

/// The army strip button under `p`: the drawn rect for a cursor, the
/// padded fingertip target when `touch_ui` carries the ui scale.
pub fn army_button_under(
    layout: &LayoutModel,
    p: Vec2,
    touch_ui: Option<f32>,
) -> Option<ArmyReach> {
    layout
        .army_buttons
        .iter()
        .flatten()
        .find(|(rect, _)| match touch_ui {
            Some(ui) => touch_pad(*rect, ui).contains(p),
            None => rect.contains(p),
        })
        .map(|(_, reach)| *reach)
}

/// Where the control-group column sits: a plate above the minimap's
/// right edge, mirroring the orders dock on the left, with one square
/// slot per group and group 1 on top. A window too short for one column
/// wraps it into more, leftward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GroupColumn {
    pub plate: Rect,
    pub slots: [Rect; crate::action::CONTROL_GROUPS],
}

/// Lays out the control-group column over `minimap`. None when the
/// minimap is hidden (a small window's dense panel covers it) or no slot
/// fits below the top bar.
pub(crate) fn group_column(ui: f32, touch_only: bool, minimap: Rect) -> Option<GroupColumn> {
    if minimap.w <= 0.0 {
        return None;
    }
    let side = if touch_only { MIN_TOUCH_TARGET } else { 40.0 } * ui;
    let (gap, pad) = (4.0 * ui, 8.0 * ui);
    let bottom = minimap.y - 8.0 * ui;
    let room = bottom - (TOP_BAR_H + 8.0) * ui - 2.0 * pad;
    let rows_fit = ((room + gap) / (side + gap)).floor();
    if rows_fit < 1.0 {
        return None;
    }
    let groups = crate::action::CONTROL_GROUPS;
    let rows = numeric::to_usize(rows_fit).min(groups);
    let columns = groups.div_ceil(rows);
    let span = |n: usize| n as f32 * side + n.saturating_sub(1) as f32 * gap;
    let (w, h) = (span(columns) + 2.0 * pad, span(rows) + 2.0 * pad);
    let plate = Rect::new(minimap.x + minimap.w - w, bottom - h, w, h);
    let slots = std::array::from_fn(|i| {
        Rect::new(
            plate.x + pad + (i / rows) as f32 * (side + gap),
            plate.y + pad + (i % rows) as f32 * (side + gap),
            side,
            side,
        )
    });
    Some(GroupColumn { plate, slots })
}

/// What a control-group slot does when pressed. Ctrl-click, or a
/// fingertip's long-press, saves the selection to any slot instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupSlot {
    /// A saved group: recall it.
    Recall(u8),
    /// The strip's "+": save the selection as this empty group.
    Assign(u8),
    /// An empty group's place, holding the strip steady.
    Empty(u8),
}

impl GroupSlot {
    /// The group number, 1-based like its key.
    pub fn number(self) -> u8 {
        match self {
            Self::Recall(n) | Self::Assign(n) | Self::Empty(n) => n,
        }
    }
}

/// The control-group slot under `p`: the drawn rect for a cursor, the
/// padded fingertip target when `touch_ui` carries the ui scale.
pub fn group_slot_under(layout: &LayoutModel, p: Vec2, touch_ui: Option<f32>) -> Option<GroupSlot> {
    layout
        .group_slots
        .iter()
        .flatten()
        .find(|(rect, _)| match touch_ui {
            Some(ui) => touch_pad(*rect, ui).contains(p),
            None => rect.contains(p),
        })
        .map(|(_, slot)| *slot)
}

/// Which side of the rect it describes a tooltip prefers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooltipSide {
    /// Above the anchor, left edges aligned — the command band's rule:
    /// the cards sit in a row, so the space above them is free.
    Above,
    /// Right of the anchor, centered on it — the orders dock's rule:
    /// the dock hugs the left edge and stacks upward, so "above" would
    /// land on the neighbouring chip instead of open screen.
    RightOf,
    /// Left of the anchor, centered on it — the control-group column's
    /// rule, mirroring the dock's on the right edge.
    LeftOf,
}

/// Places a tooltip box against the rect it describes. `gap` is the
/// clearance from the anchor and the margin held against the window
/// edges, so callers pass it already ui-scaled.
///
/// The box is clamped on screen: a tall box on a short window pins under
/// the top bar, and a wide box near the right edge slides back inside. A
/// box with nowhere to fit pins to the top, clipping its tail rather than
/// its header.
pub fn tooltip_origin(
    anchor: Rect,
    size: Vec2,
    side: TooltipSide,
    viewport: Vec2,
    top_bar_h: f32,
    gap: f32,
) -> Vec2 {
    let (x, y) = match side {
        TooltipSide::Above => (anchor.x, anchor.y - size.y - gap),
        TooltipSide::RightOf => (
            anchor.x + anchor.w + gap,
            anchor.y + (anchor.h - size.y) * 0.5,
        ),
        TooltipSide::LeftOf => (
            anchor.x - size.x - gap,
            anchor.y + (anchor.h - size.y) * 0.5,
        ),
    };
    let max_x = (viewport.x - size.x - gap).max(0.0);
    let min_y = top_bar_h + gap;
    let max_y = (viewport.y - size.y - gap).max(min_y);
    Vec2::new(x.clamp(0.0, max_x), y.clamp(min_y, max_y))
}

impl LayoutModel {
    /// Whether persistent chrome (top bar or panel band) owns this
    /// point — such clicks must never reach the world. The minimap has
    /// its own richer meaning and is tested separately.
    pub fn chrome_owns(&self, p: Vec2) -> bool {
        p.y <= self.top_bar_h
            || (self.performance.w > 0.0 && self.performance.contains(p))
            || self
                .panel_regions
                .iter()
                .any(|rect| rect.w > 0.0 && rect.contains(p))
            || (self.orders.w > 0.0 && self.orders.contains(p))
            || (self.drones.w > 0.0 && self.drones.contains(p))
            || (self.mode_ribbon.w > 0.0 && self.mode_ribbon.contains(p))
            || (self.queue_toggle.w > 0.0 && self.queue_toggle.contains(p))
            || self
                .queue_flag
                .iter()
                .any(|rect| rect.w > 0.0 && rect.contains(p))
            || [self.ghost_confirm, self.ghost_cancel, self.ghost_handle]
                .iter()
                .any(|rect| rect.w > 0.0 && rect.contains(p))
            || (self.group_column.w > 0.0 && self.group_column.contains(p))
            || (self.army_strip.w > 0.0 && self.army_strip.contains(p))
    }
}

/// The panel row a card sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardRow {
    /// The select-all button in the info box's title row.
    SelectAll,
    Roster,
    Cards,
    Queue,
    /// The Stop button above the dock.
    Stop,
    /// The drone column beside the dock.
    Drones,
}

/// A published panel card under a pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CardHit {
    pub(crate) row: CardRow,
    pub(crate) index: usize,
    pub(crate) rect: Rect,
    pub(crate) action: CardAction,
}

/// The card under `p`, searching the select-all button and the roster,
/// then command cards, then the queue, its Stop button and the drone
/// column. A fingertip
/// (`touch_ui`) hits through each card's padded touch target; a mouse
/// hits the drawn rect.
pub(crate) fn card_under(layout: &LayoutModel, p: Vec2, touch_ui: Option<f32>) -> Option<CardHit> {
    let rows: [(CardRow, &[(Rect, CardAction)]); 6] = [
        (CardRow::SelectAll, std::slice::from_ref(&layout.select_all)),
        (CardRow::Roster, &layout.roster_slots[..layout.roster_count]),
        (CardRow::Cards, &layout.cards[..layout.card_count]),
        (CardRow::Queue, &layout.queue_slots[..layout.queue_count]),
        (CardRow::Stop, std::slice::from_ref(&layout.queue_stop)),
        (CardRow::Drones, &layout.drone_slots[..layout.drone_count]),
    ];
    rows.into_iter().find_map(|(row, slots)| {
        slots
            .iter()
            .enumerate()
            .find_map(|(index, &(rect, action))| {
                let target = touch_ui.map_or(rect, |ui| touch_pad(rect, ui));
                (rect.w > 0.0 && target.contains(p)).then_some(CardHit {
                    row,
                    index,
                    rect,
                    action,
                })
            })
    })
}

#[cfg(test)]
mod tests;
