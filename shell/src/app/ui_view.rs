//! The automation surface: what the window shows, as the debug protocol
//! reports it.

use super::{App, Screen, ScreenKind};
use crate::menu::MenuView;
use crate::render;
use aftermine_protocol::UiView;
use macroquad::prelude::{Rect, screen_height};

/// A top-bar control's rect for the automation surface: reported only
/// during live play, and only while the bar draws it.
pub(super) fn live_rect(screen: &Screen, rect: Rect) -> Option<[f32; 4]> {
    (screen.kind() == ScreenKind::Playing && rect.w > 0.0)
        .then_some([rect.x, rect.y, rect.w, rect.h])
}

pub(super) fn capture_ui(screen: &Screen, app: &App) -> UiView {
    let (mode_name, menu): (&str, Option<MenuView>) = match screen {
        Screen::ColdOpen(_) => (screen.mode(), None),
        Screen::Home(home) => (screen.mode(), Some(home.view())),
        Screen::Settings { screen: sc, .. } => (screen.mode(), Some(sc.menu.view())),
        Screen::Codex { screen: codex, .. } => (screen.mode(), Some(codex.menu.view())),
        Screen::About { .. } => (screen.mode(), None),
        Screen::Lessons { screen: list, .. } => (screen.mode(), Some(list.menu.view())),
        Screen::Wizard(w) => {
            // The wizard's custom screens (grid, setup) report the same
            // protocol surface the row menus do.
            let (title, items, selected) = w.ui_surface(&app.draft);
            // The frame injected this viewport before drawing, so the
            // range reports the grid window the player sees.
            let visible = w.ui_visible_range(&app.draft, render::viewport(), render::ui_scale());
            return UiView {
                mode: screen.mode().to_string(),
                title: Some(title),
                selected: Some(selected),
                items,
                visible_range: Some(visible),
                hover: w.ui_hover(),
                chrome: None,
                panel_regions: None,
                menu_button: None,
                pause_button: None,
                group_column: None,
                army_strip: None,
                controller_notice: None,
                hud_buttons: None,
            };
        }
        Screen::Playing | Screen::Playback { .. } | Screen::FinalMap(_) => (screen.mode(), None),
        Screen::Results(results) => {
            return UiView {
                mode: screen.mode().to_string(),
                title: Some("MATCH RESULT".to_string()),
                selected: Some(results.selected()),
                items: results.items(),
                visible_range: Some([0, results.items().len()]),
                hover: results.hover(),
                chrome: None,
                panel_regions: None,
                menu_button: None,
                pause_button: None,
                group_column: None,
                army_strip: None,
                controller_notice: None,
                hud_buttons: None,
            };
        }
        Screen::Replays(shelf) => (screen.mode(), Some(shelf.view())),
        Screen::Lobby { screen: lobby, .. } => (screen.mode(), Some(lobby.menu.view())),
        Screen::Busy(busy) => (screen.mode(), Some(busy.menu.view())),
        Screen::Pause(ps) => (screen.mode(), Some(ps.menu.view())),
        Screen::Waiting(waiting) => (screen.mode(), Some(waiting.view())),
    };
    let (title, selected, items, visible_range, hover) = match menu {
        Some(MenuView {
            title,
            selected,
            items,
            visible_range,
            hover,
        }) => (
            Some(title),
            Some(selected),
            items,
            Some(visible_range),
            hover,
        ),
        None => (None, None, Vec::new(), None, None),
    };
    // Over a match, the controller's open ring is the menu that owns the
    // pad: its heading, its slices, and the one the stick points at. The
    // queue strip reports the same way.
    let (title, selected, items, visible_range) = match (screen.kind() == ScreenKind::Playing)
        .then(|| open_ring(app).or_else(|| queue_strip(app)))
        .flatten()
    {
        Some((heading, pointed, slices)) => {
            let shown = [0, slices.len()];
            (Some(heading), pointed, slices, Some(shown))
        }
        None => (title, selected, items, visible_range),
    };
    UiView {
        mode: mode_name.to_string(),
        title,
        selected,
        items,
        visible_range,
        hover,
        menu_button: live_rect(screen, app.game.presentation.layout.get().menu_button),
        pause_button: live_rect(screen, app.game.presentation.layout.get().pause_button),
        group_column: live_rect(screen, app.game.presentation.layout.get().group_column),
        army_strip: live_rect(screen, app.game.presentation.layout.get().army_strip),
        controller_notice: (screen.kind() == ScreenKind::Playing && app.input.lacks_controller())
            .then(|| render::controller_notice_text(app.game.net_role().is_some()).to_string()),
        hud_buttons: (screen.kind() == ScreenKind::Playing)
            .then(|| app.input.hud_hands().names())
            .flatten(),
        panel_regions: (screen.kind() == ScreenKind::Playing).then(|| {
            app.game
                .presentation
                .layout
                .get()
                .panel_regions
                .map(|r| [r.x, r.y, r.w, r.h])
        }),
        chrome: (screen.kind() == ScreenKind::Playing).then(|| {
            let l = app.game.presentation.layout.get();
            let m = l.minimap;
            // JSON has no Infinity: an absent panel reports the window
            // bottom, a band no click can land in.
            let panel_top = if l.panel_top.is_finite() {
                l.panel_top
            } else {
                screen_height()
            };
            let o = l.orders;
            [
                l.top_bar_h,
                panel_top,
                m.x,
                m.y,
                m.w,
                m.h,
                l.panel_right,
                o.x,
                o.y,
                o.w,
                o.h,
            ]
        }),
    }
}

/// The open ring, of commands or of groups, as the automation surface
/// reports it: its heading, the slice the stick points at, and every
/// slice's name.
fn open_ring(app: &App) -> Option<(String, Option<usize>, Vec<String>)> {
    let ring = crate::input::pad_ring::current(&app.game.view(), &app.input)?;
    let pointed = app.input.ring.as_ref()?.pointed(&ring);
    let names = ring
        .slices
        .iter()
        .map(|slice| slice.card.title.clone())
        .collect();
    Some((ring.heading, pointed, names))
}

/// The open queue strip as the automation surface reports it: Queue, the
/// lit entry, and every entry it walks, the dock's top to bottom and then
/// the drone column's.
fn queue_strip(app: &App) -> Option<(String, Option<usize>, Vec<String>)> {
    let focus = app.input.dock.as_ref()?;
    let panel = app.game.presentation.panel_model.borrow();
    let panel = panel.as_ref()?;
    let entries = crate::input::pad_dock::entries(&app.game.presentation.layout.get());
    let names = entries
        .iter()
        .map(|entry| {
            panel
                .card(entry.hit.row, entry.hit.index)
                .map_or_else(String::new, |card| card.title.clone())
        })
        .collect();
    let lit = entries.iter().position(|entry| entry.hit == focus.lit());
    Some(("Queue".to_string(), lit, names))
}
