//! The HUD's geometry for one frame, laid out without drawing.
//!
//! [`layout`] measures text through a [`Measure`] function, so it runs
//! headless in tests. [`publish`] installs the hit regions and the panel
//! model together on the presentation; input reads them, and drawing
//! consumes the [`HudGeometry`] that comes back, so a click and the frame
//! that shows its target always agree.

use super::*;
use crate::layout::LayoutModel;

/// Which typeface a measured string is set in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Face {
    /// The default body font.
    Body,
    /// The display font of the top bar, titles and costs.
    Display,
}

/// The width of a string in a face at a pixel size.
pub(crate) type Measure<'a> = &'a dyn Fn(Face, &str, f32) -> f32;

/// Measures against the window's fonts; needs the macroquad context.
pub(crate) fn window_measure(face: Face, text: &str, size: f32) -> f32 {
    match face {
        Face::Body => crate::typography::measure_body(text, crate::numeric::font_size(size)).width,
        Face::Display => crate::typography::measure(text, size).width,
    }
}

/// The window the HUD lays out against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HudEnv {
    pub(crate) viewport: Vec2,
    pub(crate) ui: f32,
}

impl HudEnv {
    /// The injected window and its UI scale this frame.
    pub(crate) fn current() -> Self {
        Self {
            viewport: viewport(),
            ui: ui_scale(),
        }
    }
}

/// One frame's HUD: the hit regions and panel model input reads, and
/// the placement drawing needs on top of them.
pub(crate) struct Hud {
    layout: LayoutModel,
    panel: Option<crate::panel::Panel>,
    geometry: HudGeometry,
}

/// What drawing needs beyond the published hit regions.
pub(crate) struct HudGeometry {
    pub(super) top_bar: Option<chrome::TopBarLayout>,
    pub(super) panel: Option<panel_draw::PanelLayout>,
    pub(super) group_column: Option<chrome::GroupColumnLayout>,
    pub(super) army_strip: Option<chrome::ArmyStripLayout>,
    pub(super) ribbon: Option<chrome::RibbonLayout>,
    pub(super) queue_toggle: Option<Rect>,
    pub(super) queue_flag: Option<chrome::QueueFlagLayout>,
    pub(super) performance: Option<performance::PerformanceLayout>,
    pub(super) ring: Option<radial::RingLayout>,
    /// What the salvage under the pointer holds, where no chrome covers it.
    pub(super) salvage_chip: Option<SalvageChip>,
    /// The hit regions as laid out before pad mode left any out; what
    /// stays, such as the toasts, keeps its place by them.
    pub(super) laid_out: LayoutModel,
}

/// The chip beside the pointer naming the salvage under it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SalvageChip {
    pub(super) text: String,
    /// The text's baseline origin.
    pub(super) at: Vec2,
    pub(super) text_w: f32,
}

/// The salvage chip for the pointer at `point`, by the same fog rule as the
/// panel; nothing where `layout` puts chrome. Touch reads salvage by
/// selecting the pile instead.
fn salvage_chip(
    game: &crate::game::Scene<'_>,
    layout: &LayoutModel,
    point: Option<Vec2>,
    ui: f32,
    measure: Measure<'_>,
) -> Option<SalvageChip> {
    let point = point.filter(|point| !layout.chrome_owns(*point))?;
    let tile = numeric::tile_at(game.presentation.camera.to_world(point));
    let text = match game.known_salvage(tile)? {
        crate::game::Salvage::Scrap(amount) => format!("scrap {amount}"),
        crate::game::Salvage::Wreck(amount) => format!("wreck {amount}"),
    };
    Some(SalvageChip {
        text_w: measure(Face::Body, &text, crate::theme::Type::Body.at(ui)),
        text,
        at: vec2(point.x + 14.0 * ui, point.y - 10.0 * ui),
    })
}

/// Lays out the HUD for the scene as it stands, before anything draws.
pub(crate) fn layout(
    game: &crate::game::Scene<'_>,
    input: &InputState,
    bindings: &crate::action::BindingMap,
    env: HudEnv,
    performance: Option<&crate::performance::PerformanceView>,
    measure: Measure<'_>,
) -> Hud {
    let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
    // In pad mode the HUD names the buttons of the controller in use.
    let hands = input.hud_hands();
    // A spectator commands nothing: no bank, unit count, or idle badge;
    // the viewer's transport bar is its own chrome. The minimap stays
    // clickable.
    let top_bar = (!game.presentation.spectating())
        .then(|| chrome::top_bar_layout(game, bindings, env, measure, hands));
    let panel = crate::panel::build_for_input(game, bindings, input);
    let panel_layout = panel
        .as_ref()
        .map(|panel| panel_draw::layout_panel(game, input, panel, env, measure));
    let geometry = panel
        .as_ref()
        .zip(panel_layout.as_ref())
        .map_or_else(panel_layout::PanelGeometry::empty, |(panel, layout)| {
            layout.geometry(panel)
        });
    let minimap = if geometry.hides_minimap {
        zero
    } else {
        minimap_rect_scaled(
            game.state.map().width(),
            game.state.map().height(),
            env.viewport,
            env.ui,
        )
    };
    let panel_regions = [geometry.info, geometry.actions];
    let panel_top = panel_regions
        .iter()
        .filter(|r| r.w > 0.0)
        .map(|r| r.y)
        .fold(f32::INFINITY, f32::min);
    let panel_right = panel_regions.iter().map(|r| r.x + r.w).fold(0.0, f32::max);
    // Pad mode draws no command cards for a ring to keep clear of, and
    // hides its legend while one is open, so a ring there is bounded by the
    // window alone and opens the same size whatever is selected.
    let ring = radial::layout(
        game,
        input,
        panel.as_ref(),
        env,
        if panel_top.is_finite() && !hands.pad_mode() {
            panel_top
        } else {
            env.viewport.y
        },
    );
    // A spectator commands no army. The strip sits on the minimap and the
    // group column on the strip.
    let army_strip = (!game.presentation.spectating())
        .then(|| chrome::army_strip_layout(game, minimap, env.ui))
        .flatten();
    let strip_plate = army_strip.as_ref().map(|strip| strip.strip.plate);
    let right_dock = strip_plate.map_or(minimap, |plate| {
        let x = minimap.x.min(plate.x);
        Rect::new(
            x,
            plate.y,
            minimap.x + minimap.w - x,
            minimap.y + minimap.h - plate.y,
        )
    });
    let group_column = if game.presentation.spectating() {
        None
    } else {
        chrome::group_column_layout(game, input, right_dock, env.ui)
    };
    let ribbon = chrome::ribbon_layout(game, input, &panel_regions, right_dock, env, measure);
    let queue_toggle =
        chrome::queue_toggle_shown(game, input, crate::platform::PLATFORM.touch_only())
            .then(|| chrome::queue_toggle_rect(env.viewport, env.ui, &panel_regions));
    let ghost_controls = crate::input::ghost_footprint(game, input).map(|footprint| {
        let bottom_chrome = [
            panel_regions[0],
            panel_regions[1],
            ribbon.as_ref().map_or(zero, |ribbon| ribbon.rect),
            minimap,
            strip_plate.unwrap_or(zero),
            queue_toggle.unwrap_or(zero),
        ];
        crate::layout::ghost_controls(
            footprint,
            crate::input::row_handle_at(game, input),
            crate::input::row_runs_down(input),
            &bottom_chrome,
            env.viewport,
            env.ui,
        )
    });
    let performance = performance.and_then(|view| {
        performance::layout(
            view,
            env,
            top_bar.as_ref().map(|bar| bar.bar.status_space),
            measure,
        )
    });
    let queue_flag = chrome::queue_flag_layout(
        game,
        input,
        env,
        performance
            .as_ref()
            .map_or(zero, super::performance::PerformanceLayout::panel),
        measure,
    );
    let mut group_slots = [None; crate::action::CONTROL_GROUPS];
    if let Some(column) = &group_column {
        for (published, (rect, slot, _)) in group_slots.iter_mut().zip(column.slots) {
            *published = Some((rect, slot));
        }
    }
    let laid_out = LayoutModel {
        performance: performance
            .as_ref()
            .map_or(zero, super::performance::PerformanceLayout::panel),
        top_bar_h: crate::layout::TOP_BAR_H * env.ui,
        panel_top,
        panel_right,
        panel_regions,
        orders: geometry.orders,
        minimap,
        idle_badge: top_bar
            .as_ref()
            .map_or(zero, chrome::TopBarLayout::idle_badge),
        alert_badge: top_bar
            .as_ref()
            .map_or(zero, chrome::TopBarLayout::alert_badge),
        group_column: group_column.as_ref().map_or(zero, |column| column.plate),
        group_slots,
        army_strip: strip_plate.unwrap_or(zero),
        army_buttons: army_strip.as_ref().map_or([None; 2], |strip| {
            [
                Some((strip.strip.all, crate::layout::ArmyReach::All)),
                Some((strip.strip.in_view, crate::layout::ArmyReach::InView)),
            ]
        }),
        menu_button: top_bar.as_ref().map_or(zero, |bar| bar.bar.menu_button),
        pause_button: top_bar.as_ref().map_or(zero, |bar| bar.bar.pause_button),
        mode_ribbon: ribbon.as_ref().map_or(zero, |ribbon| ribbon.rect),
        salvo_less: ribbon
            .as_ref()
            .and_then(|ribbon| ribbon.salvo)
            .map_or(zero, |steppers| steppers.less),
        salvo_more: ribbon
            .as_ref()
            .and_then(|ribbon| ribbon.salvo)
            .map_or(zero, |steppers| steppers.more),
        patrol_start: ribbon
            .as_ref()
            .and_then(|ribbon| ribbon.patrol)
            .map_or(zero, |buttons| buttons.start),
        ribbon_cancel: ribbon.as_ref().map_or(zero, |ribbon| ribbon.cancel),
        queue_toggle: queue_toggle.unwrap_or(zero),
        queue_flag: queue_flag
            .as_ref()
            .map_or([zero; 2], chrome::QueueFlagLayout::regions),
        ghost_confirm: ghost_controls.map_or(zero, |controls| controls.confirm),
        ghost_cancel: ghost_controls.map_or(zero, |controls| controls.cancel),
        ghost_handle: ghost_controls.map_or(zero, |controls| controls.handle),
        select_all: geometry.select_all,
        roster_slots: geometry.roster_slots,
        roster_count: geometry.roster_count,
        cards: geometry.cards,
        card_count: geometry.card_count,
        queue_slots: geometry.queue_slots,
        queue_count: geometry.queue_count,
        queue_stop: geometry.queue_stop,
        drones: geometry.drones,
        drone_slots: geometry.drone_slots,
        drone_count: geometry.drone_count,
    };
    let shown = !hands.pad_mode();
    let layout = if shown { laid_out } else { pad_mode(&laid_out) };
    let salvage_chip = salvage_chip(game, &layout, input.chrome_hover_point(), env.ui, measure);
    Hud {
        layout,
        panel,
        geometry: HudGeometry {
            top_bar,
            panel: panel_layout,
            group_column: group_column.filter(|_| shown),
            army_strip: army_strip.filter(|_| shown),
            ribbon,
            queue_toggle: queue_toggle.filter(|_| shown),
            queue_flag,
            performance,
            ring,
            salvage_chip,
            laid_out,
        },
    }
}

/// The hit regions pad mode publishes: the controls a controller's buttons
/// stand in for are left out, namely the command cards and the build
/// palette (the ring), the army strip (the bumpers), the control group
/// column (the D-pad's group ring), the menu button (Menu) and the QUEUE
/// toggle (the left trigger). Everything else stands where it was laid
/// out.
fn pad_mode(layout: &LayoutModel) -> LayoutModel {
    let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
    let [info, _] = layout.panel_regions;
    LayoutModel {
        panel_regions: [info, zero],
        cards: [(zero, crate::panel::CardAction::None); crate::panel::MAX_CARDS],
        card_count: 0,
        group_column: zero,
        group_slots: [None; crate::action::CONTROL_GROUPS],
        army_strip: zero,
        army_buttons: [None; 2],
        menu_button: zero,
        queue_toggle: zero,
        ..*layout
    }
}

/// Installs the hit regions and the panel model together, and returns
/// what drawing needs. Input looks a card up in the model by the slot it
/// hit, so the two must never come from different layouts.
pub(crate) fn publish(presentation: &crate::game::Presentation, hud: Hud) -> HudGeometry {
    presentation.layout.set(hud.layout);
    *presentation.panel_model.borrow_mut() = hud.panel;
    hud.geometry
}

/// Lays out the HUD and publishes it.
pub(crate) fn refresh(
    game: &crate::game::Scene<'_>,
    input: &InputState,
    bindings: &crate::action::BindingMap,
    env: HudEnv,
    performance: Option<&crate::performance::PerformanceView>,
    measure: Measure<'_>,
) -> HudGeometry {
    publish(
        game.presentation,
        layout(game, input, bindings, env, performance, measure),
    )
}

#[cfg(test)]
mod tests;
