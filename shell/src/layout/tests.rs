use super::*;
use crate::platform::Platform;
use macroquad::prelude::vec2;

#[test]
fn selection_corner_owns_its_arms_but_not_the_open_notch() {
    let model = LayoutModel {
        top_bar_h: 40.0,
        panel_regions: [
            Rect::new(0.0, 500.0, 228.0, 300.0),
            Rect::new(228.0, 724.0, 500.0, 76.0),
        ],
        orders: Rect::new(0.0, 388.0, 204.0, 112.0),
        ..LayoutModel::default()
    };
    assert!(model.chrome_owns(vec2(100.0, 600.0)));
    assert!(model.chrome_owns(vec2(400.0, 760.0)));
    assert!(model.chrome_owns(vec2(100.0, 410.0)));
    assert!(!model.chrome_owns(vec2(400.0, 600.0)));
    assert!(!model.chrome_owns(vec2(229.0, 723.0)));
    assert!(!model.chrome_owns(vec2(800.0, 760.0)));
}

#[test]
fn card_hits_pad_for_fingertips_and_search_roster_first() {
    let mut model = LayoutModel::default();
    let chip = Rect::new(100.0, 500.0, 24.0, 24.0);
    let card = Rect::new(200.0, 500.0, 60.0, 60.0);
    model.roster_slots[0] = (
        chip,
        CardAction::FilterKind(aftermine_sim::UnitKind::Harvester),
    );
    model.roster_count = 1;
    model.cards[0] = (Rect::new(0.0, 0.0, 0.0, 0.0), CardAction::Upgrade);
    model.cards[1] = (card, CardAction::ArmRally);
    model.card_count = 2;
    model.cards[2] = (Rect::new(300.0, 500.0, 60.0, 60.0), CardAction::ClearRally);

    let beside_chip = vec2(chip.right() + 5.0, chip.center().y);
    assert_eq!(
        card_under(&model, beside_chip, None),
        None,
        "a mouse hits the drawn chip"
    );
    let hit = card_under(&model, beside_chip, Some(1.0)).expect("a fingertip reaches the pad");
    assert_eq!((hit.row, hit.index, hit.rect), (CardRow::Roster, 0, chip));

    let hit = card_under(&model, card.center(), None).expect("the live card");
    assert_eq!(
        (hit.row, hit.index, hit.action),
        (CardRow::Cards, 1, CardAction::ArmRally)
    );
    assert_eq!(
        card_under(&model, vec2(0.0, 0.0), Some(1.0)),
        None,
        "zero-size slots are empty"
    );
    assert_eq!(
        card_under(&model, vec2(330.0, 530.0), None),
        None,
        "past the live count"
    );
}

#[test]
fn the_select_all_button_hits_like_a_card_and_only_while_offered() {
    let mut model = LayoutModel::default();
    let all = CardAction::SelectAllUnits(aftermine_sim::UnitKind::Sentinel);
    assert_eq!(
        card_under(&model, vec2(0.0, 0.0), Some(1.0)),
        None,
        "no button, no hit"
    );
    let button = Rect::new(150.0, 400.0, 52.0, 26.0);
    model.select_all = (button, all);
    let hit = card_under(&model, button.center(), None).expect("the drawn button");
    assert_eq!(
        (hit.row, hit.index, hit.action),
        (CardRow::SelectAll, 0, all)
    );
    let below = vec2(button.center().x, button.bottom() + 6.0);
    assert_eq!(card_under(&model, below, None), None);
    assert_eq!(
        card_under(&model, below, Some(1.0)).map(|hit| hit.row),
        Some(CardRow::SelectAll),
        "a fingertip reaches its pad"
    );
}

/// A 1280x800 layout whose only chrome is the top bar and a full-width
/// band from `panel_top` down.
fn compute_at(panel_top: f32, ui: f32) -> LayoutModel {
    LayoutModel {
        top_bar_h: TOP_BAR_H * ui,
        panel_top,
        panel_right: 1280.0,
        panel_regions: [
            Rect::new(0.0, panel_top, 1280.0, (800.0 - panel_top).max(0.0)),
            Rect::new(0.0, 0.0, 0.0, 0.0),
        ],
        ..LayoutModel::default()
    }
}

#[test]
fn the_panel_band_owns_exactly_below_its_top() {
    let m = compute_at(700.0, 1.0);
    assert!(m.chrome_owns(vec2(600.0, 770.0)));
    assert!(m.chrome_owns(vec2(600.0, 700.0)));
    assert!(
        !m.chrome_owns(vec2(600.0, 699.0)),
        "the band must not swallow the midfield"
    );
}

#[test]
fn the_band_owns_its_width_and_the_dock_its_rect() {
    let mut m = compute_at(700.0, 1.0);
    m.panel_right = 600.0;
    m.panel_regions[0].w = 600.0;
    m.orders = Rect::new(0.0, 500.0, 60.0, 200.0);
    assert!(m.chrome_owns(vec2(400.0, 750.0)), "inside the band");
    assert!(
        !m.chrome_owns(vec2(900.0, 750.0)),
        "right of a content-width band is world, not chrome"
    );
    assert!(
        m.chrome_owns(vec2(30.0, 600.0)),
        "the orders dock is chrome"
    );
    assert!(
        !m.chrome_owns(vec2(100.0, 600.0)),
        "beside the dock stays world"
    );
}

#[test]
fn no_panel_means_no_band_at_all() {
    let m = compute_at(f32::INFINITY, 2.0);
    assert!(!m.chrome_owns(vec2(600.0, 799.0)));
    assert!(m.chrome_owns(vec2(600.0, 30.0)), "the top bar always owns");
}

#[test]
fn an_armed_mode_ribbon_owns_its_world_pixels() {
    let mut m = compute_at(f32::INFINITY, 1.0);
    m.mode_ribbon = Rect::new(220.0, 640.0, 280.0, MIN_TOUCH_TARGET);
    m.queue_toggle = Rect::new(116.0, 640.0, 96.0, MIN_TOUCH_TARGET);
    assert!(m.chrome_owns(m.mode_ribbon.center()));
    assert!(
        m.chrome_owns(m.queue_toggle.center()),
        "QUEUE is chrome too"
    );
    m.queue_flag = [
        Rect::new(0.0, 40.0, 1280.0, 3.0),
        Rect::new(530.0, 43.0, 130.0, 28.0),
    ];
    for rect in m.queue_flag {
        assert!(
            m.chrome_owns(rect.center()),
            "so is the queue flag, over the world it hides"
        );
    }
    assert!(
        !m.chrome_owns(vec2(219.0, 660.0)),
        "beside the ribbon remains battlefield"
    );
}

#[test]
fn the_menu_button_sits_in_the_top_bar_with_a_full_touch_target() {
    for ui in [0.75, 1.0, 1.25, 1.5] {
        for width in [640.0, 1133.0, 1280.0, 1920.0] {
            for touch_only in [false, true] {
                let button = menu_button_rect(width, ui, touch_only);
                assert!(
                    button.y >= 0.0 && button.y + button.h <= TOP_BAR_H * ui,
                    "the drawn button stays inside the bar at {width}px, ui {ui}"
                );
                let pad = touch_pad(button, ui);
                assert!(pad.w >= MIN_TOUCH_TARGET * ui && pad.h >= MIN_TOUCH_TARGET * ui);
                assert!(
                    pad.x + pad.w <= width,
                    "the fingertip target stays on screen at {width}px, ui {ui}"
                );
                if touch_only {
                    assert!(
                        crate::tests::support::clears_rounded_corners(button, vec2(width, 800.0)),
                        "clear of a rounded screen corner at {width}px, ui {ui}"
                    );
                }
            }
        }
    }
}

/// Typical desktop widths at 1x: a four-digit bank, a two-digit
/// income, and a PAUSED status.
fn sample_text(ui: f32) -> TopBarText {
    TopBarText {
        scrap: 44.0 * ui,
        passive: 120.0 * ui,
        units_label: 38.0 * ui,
        units: 24.0 * ui,
        idle: Some(70.0 * ui),
        alert: None,
        status: 76.0 * ui,
    }
}

#[test]
fn the_desktop_top_bar_reads_left_to_right_without_overlap() {
    let text = sample_text(1.0);
    let bar = top_bar(1280.0, 1.0, Platform::Desktop, text);
    let right = |rect: Rect| rect.x + rect.w;
    assert!(bar.scrap_label_x < bar.scrap_x);
    assert!(bar.scrap_x + text.scrap <= bar.passive_x);
    assert!(bar.passive_x + text.passive <= bar.units_x);
    assert!(bar.units_x + text.units_label <= bar.count_x);
    assert!(bar.count_x + text.units <= bar.idle_badge.x);
    assert!(
        bar.idle_badge.w > text.idle.unwrap(),
        "the badge holds its text"
    );
    assert!(bar.status_x + text.status < bar.pause_button.x);
    assert!(right(bar.pause_button) < bar.menu_button.x);
    assert!(right(bar.menu_button) <= 1280.0);
    assert_eq!(bar.status_space, (right(bar.idle_badge), bar.status_x));
    for rect in [bar.idle_badge, bar.pause_button, bar.menu_button] {
        assert!(
            rect.y >= 0.0 && rect.y + rect.h <= TOP_BAR_H,
            "{rect:?} stays inside the bar"
        );
    }

    let short_bank = top_bar(
        1280.0,
        1.0,
        Platform::Desktop,
        TopBarText { scrap: 1.0, ..text },
    );
    assert_eq!(
        short_bank.passive_x, bar.passive_x,
        "a short bank keeps the minimum"
    );
    let long_income = top_bar(
        1280.0,
        1.0,
        Platform::Desktop,
        TopBarText {
            passive: text.passive + 40.0,
            ..text
        },
    );
    assert_eq!(
        long_income.units_x,
        bar.units_x + 40.0,
        "a long income pushes the count"
    );

    let touch = top_bar(1280.0, 1.0, Platform::Touch, text);
    assert!(
        touch.scrap_label_x > bar.scrap_label_x,
        "touch holds the bank off the corner"
    );
    assert!(right(touch.menu_button) < right(bar.menu_button));

    let no_idle = top_bar(
        1280.0,
        1.0,
        Platform::Desktop,
        TopBarText { idle: None, ..text },
    );
    assert_eq!(no_idle.idle_badge, Rect::new(0.0, 0.0, 0.0, 0.0));
    assert_eq!(no_idle.status_space.0, no_idle.count_x + text.units);
}

#[test]
fn apple_tv_puts_the_pause_button_where_the_menu_button_stands_elsewhere() {
    let desktop = top_bar(1280.0, 1.0, Platform::Desktop, sample_text(1.0));
    let tv = top_bar(1280.0, 1.0, Platform::Tv, sample_text(1.0));
    assert_eq!(tv.pause_button, desktop.menu_button);
    assert_eq!(tv.menu_button, Rect::new(0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        tv.status_x - desktop.status_x,
        desktop.menu_button.x - desktop.pause_button.x,
        "the clock follows the pause button"
    );
    assert_eq!(
        tv.status_space.0, desktop.status_space.0,
        "the left group stays"
    );
}

#[test]
fn the_group_column_stacks_above_the_minimap_and_wraps_when_short() {
    for (viewport, touch_only) in [
        (vec2(1280.0, 800.0), false),
        (vec2(1194.0, 834.0), true),
        (vec2(1133.0, 744.0), true),
    ] {
        let minimap = crate::render::minimap_rect_scaled(64, 40, viewport, 1.0);
        let column = group_column(1.0, touch_only, minimap).expect("room above the minimap");
        assert!(
            column.slots.iter().all(|slot| slot.x == column.slots[0].x),
            "{viewport}: one column"
        );
        assert!(
            column.slots.windows(2).all(|pair| pair[0].y < pair[1].y),
            "group 1 on top"
        );
        assert_eq!(column.plate.x + column.plate.w, minimap.x + minimap.w);
        assert!(
            column.plate.y + column.plate.h < minimap.y,
            "above the minimap"
        );
        assert!(column.plate.y >= TOP_BAR_H, "below the top bar");
        for slot in column.slots {
            assert!(column.plate.contains(slot.center()));
            if touch_only {
                assert!(slot.w >= MIN_TOUCH_TARGET && slot.h >= MIN_TOUCH_TARGET);
            }
        }
    }
    let small = vec2(640.0, 400.0);
    let minimap = crate::render::minimap_rect_scaled(64, 40, small, 1.0);
    let column = group_column(1.0, true, minimap).expect("wrapped");
    assert!(
        column.slots.iter().any(|slot| slot.x != column.slots[0].x),
        "wraps"
    );
    assert!(column.plate.y >= TOP_BAR_H);
    assert!(column.plate.x >= 0.0);
    assert!(
        group_column(1.0, true, Rect::new(0.0, 0.0, 0.0, 0.0)).is_none(),
        "no minimap, no column"
    );
}

#[test]
fn the_alert_badge_follows_the_idle_badge_or_takes_its_place() {
    let text = TopBarText {
        alert: Some(90.0),
        ..sample_text(1.0)
    };
    let bar = top_bar(1280.0, 1.0, Platform::Desktop, text);
    assert_eq!(bar.alert_badge.x, bar.idle_badge.x + bar.idle_badge.w + 8.0);
    assert_eq!(bar.alert_badge.w, 108.0);
    let alone = top_bar(
        1280.0,
        1.0,
        Platform::Desktop,
        TopBarText { idle: None, ..text },
    );
    assert_eq!(alone.alert_badge.x, bar.idle_badge.x, "no idle, same slot");
    let quiet = top_bar(1280.0, 1.0, Platform::Desktop, sample_text(1.0));
    assert_eq!(quiet.alert_badge, Rect::new(0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        quiet.idle_badge, bar.idle_badge,
        "an alert moves nothing else"
    );
}

#[test]
fn the_top_bar_keeps_its_groups_in_order_and_on_screen() {
    for ui in [0.75, 1.0, 1.25, 1.5] {
        for width in [640.0, 1024.0, 1133.0, 1194.0, 1280.0, 1920.0] {
            for platform in [Platform::Desktop, Platform::Touch] {
                let bar = top_bar(width, ui, platform, sample_text(ui));
                assert!(bar.scrap_label_x < bar.scrap_x);
                assert!(bar.scrap_x < bar.passive_x && bar.passive_x < bar.units_x);
                assert!(bar.units_x < bar.count_x && bar.count_x < bar.idle_badge.x);
                assert!(bar.status_x + sample_text(ui).status < bar.pause_button.x);
                let pad = touch_pad(bar.menu_button, ui);
                let pause_pad = touch_pad(bar.pause_button, ui);
                assert!(
                    pause_pad.x + pause_pad.w <= pad.x + 0.001,
                    "the fingertip targets meet without overlapping at {width}px @{ui}"
                );
                assert_eq!(bar.pause_button.size(), bar.menu_button.size());
                assert_eq!(bar.pause_button.y, bar.menu_button.y);
                assert!(pad.x + pad.w <= width, "{width}px @{ui} {platform:?}");
            }
        }
    }
}

const VIEW: Vec2 = Vec2::new(1280.0, 800.0);

#[test]
fn a_dock_tooltip_tracks_the_chip_it_describes() {
    // Two chips of a full dock, hundreds of px apart: each tooltip
    // centers on its own chip, not on the band.
    let size = Vec2::new(240.0, 90.0);
    let top = Rect::new(8.0, 300.0, 44.0, 44.0);
    let bottom = Rect::new(8.0, 620.0, 44.0, 44.0);
    let a = tooltip_origin(top, size, TooltipSide::RightOf, VIEW, 32.0, 6.0);
    let b = tooltip_origin(bottom, size, TooltipSide::RightOf, VIEW, 32.0, 6.0);
    assert_eq!(a.x, 58.0, "clear of the dock, not under the pointer");
    assert_eq!(a.y + size.y * 0.5, top.y + top.h * 0.5);
    assert_eq!(b.y + size.y * 0.5, bottom.y + bottom.h * 0.5);
}

#[test]
fn a_group_tooltip_stands_left_of_its_column() {
    let size = Vec2::new(240.0, 90.0);
    let slot = Rect::new(1180.0, 400.0, 92.0, 40.0);
    let o = tooltip_origin(slot, size, TooltipSide::LeftOf, VIEW, 32.0, 6.0);
    assert_eq!(o.x + size.x, slot.x - 6.0, "clear of the column");
    assert_eq!(o.y + size.y * 0.5, slot.y + slot.h * 0.5);
}

#[test]
fn a_tall_tooltip_stops_at_the_top_bar() {
    // A five-line tooltip raised from a chip near the top of a
    // short window: the header must stay readable, so the box pins
    // below the bar instead of going negative.
    let chip = Rect::new(8.0, 90.0, 44.0, 44.0);
    let size = Vec2::new(240.0, 200.0);
    let o = tooltip_origin(
        chip,
        size,
        TooltipSide::RightOf,
        Vec2::new(1024.0, 400.0),
        32.0,
        6.0,
    );
    assert_eq!(o.y, 38.0, "top bar + gap");
    // Taller than the window has room for: still the top, never a
    // max that fell below the min.
    let o = tooltip_origin(
        chip,
        Vec2::new(240.0, 900.0),
        TooltipSide::RightOf,
        Vec2::new(1024.0, 400.0),
        32.0,
        6.0,
    );
    assert_eq!(o.y, 38.0);
}

#[test]
fn a_wide_tooltip_slides_back_inside_the_window() {
    let card = Rect::new(1150.0, 700.0, 66.0, 80.0);
    let size = Vec2::new(300.0, 60.0);
    let o = tooltip_origin(card, size, TooltipSide::Above, VIEW, 32.0, 6.0);
    assert_eq!(o.x, 974.0, "1280 - 300 - 6");
    assert_eq!(o.y, 634.0, "above the card, not above the band");
    // Wider than the window: pinned left, never a negative origin.
    let o = tooltip_origin(
        card,
        Vec2::new(2000.0, 60.0),
        TooltipSide::Above,
        VIEW,
        32.0,
        6.0,
    );
    assert_eq!(o.x, 0.0);
}

#[test]
fn ghost_controls_hang_below_the_ghost_inside_the_window() {
    let viewport = Vec2::new(1133.0, 744.0);
    let size = MIN_TOUCH_TARGET;
    let inside = |rect: Rect| {
        rect.x >= 0.0
            && rect.y >= TOP_BAR_H
            && rect.right() <= viewport.x
            && rect.bottom() <= viewport.y
    };
    let middle = Rect::new(500.0, 400.0, 32.0, 32.0);
    let controls = ghost_controls(middle, None, false, &[], viewport, 1.0);
    assert!(controls.confirm.y >= middle.bottom(), "below the ghost");
    assert_eq!(controls.cancel.y, controls.confirm.y, "side by side");
    assert!(
        controls.cancel.right() <= controls.confirm.x,
        "the cross first"
    );
    assert_eq!(controls.confirm.w, size);
    assert_eq!(controls.handle.w, 0.0, "no handle offered, none laid out");

    let at_foot = Rect::new(500.0, viewport.y - 40.0, 32.0, 32.0);
    let controls = ghost_controls(at_foot, None, false, &[], viewport, 1.0);
    assert!(
        controls.confirm.bottom() <= at_foot.y,
        "above at the window's foot"
    );

    let palette = Rect::new(0.0, middle.bottom() + 20.0, viewport.x, 200.0);
    let controls = ghost_controls(middle, None, false, &[palette], viewport, 1.0);
    assert!(
        controls.confirm.bottom() <= middle.y,
        "above when bottom chrome is in the way"
    );
    let aside = Rect::new(0.0, middle.bottom(), 100.0, 200.0);
    let controls = ghost_controls(middle, None, false, &[aside], viewport, 1.0);
    assert!(
        controls.confirm.y >= middle.bottom(),
        "chrome off to the side leaves room"
    );

    let flagged = ghost_controls(middle, None, true, &[], viewport, 1.0);
    assert!(
        flagged.confirm.bottom() <= middle.y,
        "above for a row pulled downward"
    );
    let under_bar = Rect::new(500.0, TOP_BAR_H + 4.0, 32.0, 32.0);
    let controls = ghost_controls(under_bar, None, true, &[], viewport, 1.0);
    assert!(
        controls.confirm.y >= under_bar.bottom(),
        "but below when the bar leaves no room above"
    );

    for footprint in [
        Rect::new(-20.0, 300.0, 32.0, 32.0),
        Rect::new(viewport.x - 10.0, 300.0, 32.0, 32.0),
        Rect::new(500.0, viewport.y - 20.0, 32.0, 32.0),
    ] {
        let controls = ghost_controls(
            footprint,
            Some(footprint.center()),
            false,
            &[],
            viewport,
            1.0,
        );
        assert!(
            inside(controls.confirm) && inside(controls.cancel),
            "{footprint:?}"
        );
        assert_eq!(controls.handle.center(), footprint.center());
    }
}

#[test]
fn the_army_strip_sits_on_the_minimap_with_its_square_under_the_group_column() {
    for (viewport, touch_only) in [
        (vec2(1280.0, 800.0), false),
        (vec2(1194.0, 834.0), true),
        (vec2(1133.0, 744.0), true),
    ] {
        let minimap = crate::render::minimap_rect_scaled(64, 40, viewport, 1.0);
        let strip = army_strip(1.0, touch_only, minimap).expect("room above the minimap");
        assert_eq!(strip.plate.x, minimap.x);
        assert_eq!(strip.plate.w, minimap.w);
        assert!(
            strip.plate.y + strip.plate.h < minimap.y,
            "above the minimap"
        );
        for button in [strip.all, strip.in_view] {
            assert!(strip.plate.contains(button.center()));
            if touch_only {
                assert!(button.h >= MIN_TOUCH_TARGET);
            }
        }
        assert!(strip.all.x + strip.all.w < strip.in_view.x, "side by side");
        assert!(
            strip.all.w > 2.0 * strip.in_view.w,
            "the army button is wide"
        );
        // The column stands on the strip, its right-hand slots over the
        // square.
        let dock = Rect::new(
            minimap.x,
            strip.plate.y,
            minimap.w,
            minimap.y + minimap.h - strip.plate.y,
        );
        let column = group_column(1.0, touch_only, dock).expect("room above the strip");
        assert!(column.plate.y + column.plate.h < strip.plate.y);
        let slot = column.slots[0];
        assert_eq!(
            (slot.x, slot.w, slot.h),
            (strip.in_view.x, strip.in_view.w, strip.in_view.h)
        );
    }
}

#[test]
fn a_narrow_minimap_widens_the_strip_leftward_and_none_hides_it() {
    let minimap = Rect::new(1100.0, 600.0, 90.0, 150.0);
    let strip = army_strip(1.0, false, minimap).expect("a strip");
    assert_eq!(strip.plate.x + strip.plate.w, minimap.x + minimap.w);
    assert!(strip.plate.w > minimap.w);
    assert!(strip.all.w >= 2.0 * strip.in_view.w);
    assert!(army_strip(1.0, false, Rect::new(0.0, 0.0, 0.0, 0.0)).is_none());
    assert!(
        army_strip(1.0, true, Rect::new(1100.0, 90.0, 150.0, 100.0)).is_none(),
        "no room under the top bar"
    );
}

#[test]
fn army_buttons_hit_exactly_for_a_cursor_and_padded_for_a_finger() {
    let strip = army_strip(1.0, false, Rect::new(1000.0, 600.0, 220.0, 150.0)).unwrap();
    let model = LayoutModel {
        army_strip: strip.plate,
        army_buttons: [
            Some((strip.all, ArmyReach::All)),
            Some((strip.in_view, ArmyReach::InView)),
        ],
        ..LayoutModel::default()
    };
    assert_eq!(
        army_button_under(&model, strip.all.center(), None),
        Some(ArmyReach::All)
    );
    assert_eq!(
        army_button_under(&model, strip.in_view.center(), None),
        Some(ArmyReach::InView)
    );
    let below = vec2(
        strip.in_view.center().x,
        strip.in_view.y + strip.in_view.h + 1.0,
    );
    assert_eq!(army_button_under(&model, below, None), None);
    assert_eq!(
        army_button_under(&model, below, Some(1.0)),
        Some(ArmyReach::InView),
        "a 40 px square pads out to a fingertip"
    );
    assert!(model.chrome_owns(vec2(strip.plate.x + 2.0, strip.plate.y + 2.0)));
    assert!(!model.chrome_owns(vec2(strip.plate.x - 2.0, strip.plate.y + 2.0)));
    assert!(!LayoutModel::default().chrome_owns(strip.all.center()));
    assert_eq!(ArmyReach::All.action(), crate::action::Action::SelectArmy);
    assert_eq!(
        ArmyReach::InView.action(),
        crate::action::Action::SelectArmyInView
    );
}

#[test]
fn the_corner_model_covers_the_roundest_ipad() {
    // The iPad mini's display mask, measured in its simulator: how far in
    // from the side edge the display starts, at each depth from the top or
    // bottom edge, in points.
    for (depth, mask) in [
        (3.0, 31.5),
        (6.0, 24.5),
        (10.0, 18.5),
        (14.0, 14.0),
        (20.0, 9.0),
        (30.0, 3.5),
    ] {
        assert!(
            corner_clearance(depth) >= mask,
            "{depth}pt from the edge, the model clears {} of the mask's {mask}",
            corner_clearance(depth)
        );
    }
    assert_eq!(corner_clearance(60.0), 0.0);
    let m = corner_margin();
    assert!(
        (corner_clearance(m) - m).abs() < 0.01,
        "the margin sits on the curve"
    );
}
