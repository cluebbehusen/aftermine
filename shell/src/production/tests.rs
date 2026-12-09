use super::*;
use aftermine_sim::{BuildingKind, PlayerCommand, Scenario};
use macroquad::prelude::vec2;

fn factories(scrap: u32) -> Game {
    foundries(scrap, 1)
}

/// The home Foundry plus `extra` more, all selected.
fn foundries(scrap: u32, extra: usize) -> Game {
    let mut scenario = Scenario::skirmish();
    scenario.players[0].scrap = scrap;
    for (x, y) in [(9, 3), (13, 1), (16, 1)].into_iter().take(extra) {
        scenario
            .buildings
            .push(aftermine_sim::scenario::BuildingSpec {
                player: 0,
                kind: BuildingKind::Foundry,
                x,
                y,
            });
    }
    let mut game = Game::with_viewport(scenario, vec2(1280.0, 800.0)).unwrap();
    game.presentation.selection.set_buildings(
        game.state
            .buildings()
            .iter()
            .filter(|b| b.player == game.presentation.human)
            .map(|b| b.id)
            .collect(),
    );
    game
}

#[test]
fn a_paid_foundry_blueprint_keeps_the_seat_commanding_but_is_no_home_target() {
    let mut game = factories(500);
    let home = game.view().own_foundries().next().unwrap().clone();
    let worker = game
        .state
        .units()
        .iter()
        .find(|u| u.player == game.presentation.human && u.kind.stats().harvest.is_some())
        .unwrap()
        .id;
    let mut snapshot = serde_json::to_value(&*game.state).unwrap();
    snapshot["buildings"].as_array_mut().unwrap().retain(|b| {
        b["player"] != serde_json::json!(game.presentation.human)
            || b["id"] == serde_json::json!(home.id)
    });
    let site = snapshot["buildings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|b| b["id"] == serde_json::json!(home.id))
        .unwrap();
    site["phase"] = serde_json::json!({"phase": "provisional"});
    site["hp"] = aftermine_sim::stats::site_start_hp(home.stats().max_hp).into();
    let unit = snapshot["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["id"] == serde_json::json!(worker))
        .unwrap();
    unit["order"] = serde_json::to_value(aftermine_sim::Order::Found {
        kind: home.kind,
        anchor: home.anchor,
    })
    .unwrap();
    *game.state = serde_json::from_value(snapshot).unwrap();
    game.state.validate_invariants().unwrap();
    assert!(game.state.result().is_none());
    assert!(!game.state.player(game.presentation.human).resigned);
    assert!(game.view().own_foundries().next().is_none());
    assert!(Production::inspect(&game.view()).selected.accepts);
}

fn slot(kind: UnitKind) -> usize {
    BuildingKind::Foundry
        .base_stats()
        .produces
        .iter()
        .position(|k| *k == kind)
        .unwrap()
}

fn stage_train(game: &mut Game, building: BuildingId, kinds: &[UnitKind]) {
    for &kind in kinds {
        game.issue(Command::Train { building, kind });
    }
}

#[test]
fn grouped_training_queues_one_each_and_funds_the_shortest_staged_queue_when_short() {
    let harvester = UnitKind::Harvester.stats().cost;
    let sentinel = UnitKind::Sentinel.stats().cost;
    let mut game = factories(3 * harvester + sentinel);
    let ids = game.presentation.selection.buildings().to_vec();
    game.presentation
        .selection
        .set_buildings(vec![ids[1], ids[0], ids[1]]);
    let before = game.state.hash();
    train(&mut game, slot(UnitKind::Harvester));
    train(&mut game, slot(UnitKind::Sentinel));
    train(&mut game, slot(UnitKind::Harvester));
    train(&mut game, slot(UnitKind::Harvester));
    assert_eq!(
        game.state.hash(),
        before,
        "preview never advances the match"
    );
    let targets: Vec<_> = game
        .pending
        .iter()
        .map(|pc| match pc.command {
            Command::Train { building, kind } => (building, kind),
            _ => panic!("ordinary train only"),
        })
        .collect();
    assert_eq!(
        targets,
        vec![
            (ids[0], UnitKind::Harvester),
            (ids[1], UnitKind::Harvester),
            (ids[0], UnitKind::Sentinel),
            (ids[1], UnitKind::Harvester),
        ],
        "a covering bank queues one at each; a short one goes to the queue \
         that empties first, counting presses staged while paused"
    );
    assert!(
        game.presentation
            .toasts
            .iter()
            .any(|t| t.text == "Queued 1 of 2: not enough scrap")
    );
    let (cards, counts) = Production::inspect(&game.view()).collective_queue();
    assert_eq!(cards[0].title, "Harvester x 3");
    assert_eq!((counts[0].count, counts[0].active), (3, 2));
    let events = game.do_tick().events;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, aftermine_sim::Event::CommandRejected { .. }))
    );
    for id in ids {
        assert_eq!(game.state.building(id).unwrap().queue.len(), 2);
    }
}

#[test]
fn a_short_bank_funds_an_idle_producer_over_a_busy_lower_id() {
    let mut game = factories(UnitKind::Sentinel.stats().cost + UnitKind::Harvester.stats().cost);
    let ids = game.presentation.selection.buildings().to_vec();
    stage_train(&mut game, ids[0], &[UnitKind::Sentinel]);
    let batch = Production::inspect(&game.view())
        .batch(slot(UnitKind::Harvester))
        .unwrap();
    assert_eq!(batch.recipients, vec![ids[1]]);
    assert_eq!(batch.reason.as_deref(), Some("not enough scrap"));
}

#[test]
fn grouped_training_ranks_remaining_time_before_queue_length() {
    let mut game = factories(
        UnitKind::Sentinel.stats().cost
            + 2 * UnitKind::Surveyor.stats().cost
            + UnitKind::Harvester.stats().cost,
    );
    let ids = game.presentation.selection.buildings().to_vec();
    stage_train(&mut game, ids[0], &[UnitKind::Sentinel]);
    stage_train(&mut game, ids[1], &[UnitKind::Surveyor, UnitKind::Surveyor]);
    assert!(
        2 * UnitKind::Surveyor.stats().train_ticks < UnitKind::Sentinel.stats().train_ticks,
        "two Surveyors finish before one Sentinel"
    );
    let batch = Production::inspect(&game.view())
        .batch(slot(UnitKind::Harvester))
        .unwrap();
    assert_eq!(batch.recipients, vec![ids[1]]);
    assert_eq!(batch.reason.as_deref(), Some("not enough scrap"));
}

#[test]
fn grouped_training_breaks_an_equal_queue_by_head_progress() {
    let cost = UnitKind::Harvester.stats().cost;
    let mut game = factories(3 * cost);
    let ids = game.presentation.selection.buildings().to_vec();
    stage_train(&mut game, ids[1], &[UnitKind::Harvester]);
    for _ in 0..3 {
        game.do_tick();
    }
    assert!(game.state.building(ids[1]).unwrap().training_progress() > 0);
    stage_train(&mut game, ids[0], &[UnitKind::Harvester]);
    let production = Production::inspect(&game.view());
    assert_eq!(production.selected.scrap, cost);
    assert_eq!(
        production
            .batch(slot(UnitKind::Harvester))
            .unwrap()
            .recipients,
        vec![ids[1]]
    );
}

#[test]
fn grouped_training_skips_full_and_upgrading_producers_before_ranking() {
    let cost = UnitKind::Harvester.stats().cost;
    let mut game = foundries(
        aftermine_sim::stats::RULES.queue_cap.fit::<u32>() * UnitKind::Surveyor.stats().cost
            + 4 * UnitKind::Sentinel.stats().cost
            + cost,
        2,
    );
    let ids = game.presentation.selection.buildings().to_vec();
    stage_train(
        &mut game,
        ids[1],
        &[UnitKind::Surveyor; aftermine_sim::stats::RULES.queue_cap],
    );
    stage_train(&mut game, ids[2], &[UnitKind::Sentinel; 4]);
    let mut selected = SelectedBuildings::inspect(&game.view());
    assert!(
        queue_ticks(&selected.buildings[1]) < queue_ticks(&selected.buildings[2]),
        "the full queue would otherwise rank first"
    );
    // No producing kind has an upgrade rung, so only a forged snapshot
    // holds a producer mid-upgrade.
    selected.buildings[0].phase = aftermine_sim::BuildingPhase::Upgrading {
        progress: 0,
        prior_hp: 1,
    };
    let batch = Production::from_selected(selected)
        .batch(slot(UnitKind::Harvester))
        .unwrap();
    assert_eq!(batch.recipients, vec![ids[2]]);
    assert_eq!(batch.reason.as_deref(), Some("1 queue full, 1 offline"));
}

#[test]
fn grouped_production_skips_full_queues_including_staged_purchases() {
    let mut game = factories(5000);
    let ids = game.presentation.selection.buildings().to_vec();
    for _ in 0..aftermine_sim::stats::RULES.queue_cap {
        game.issue(Command::Train {
            building: ids[0],
            kind: UnitKind::Harvester,
        });
    }
    let batch = Production::inspect(&game.view()).batch(0).unwrap();
    assert_eq!(batch.recipients, vec![ids[1]]);
    assert_eq!(batch.reason.as_deref(), Some("1 queue full"));
    for _ in 0..aftermine_sim::stats::RULES.queue_cap + 2 {
        train(&mut game, 0);
    }
    assert_eq!(
        game.pending.len(),
        aftermine_sim::stats::RULES.queue_cap * 2
    );
    let panel =
        crate::panel::build_for_palette(&game.view(), &BindingMap::classic(), false).unwrap();
    assert_eq!(panel.queue.len(), 1, "sixteen paid units occupy one tile");
    assert_eq!(panel.queue_groups[0].count, 16);
    assert!(
        panel
            .cards
            .iter()
            .filter(|c| c.cost.is_some())
            .all(|c| !c.enabled)
    );
    assert!(
        !game
            .do_tick()
            .events
            .iter()
            .any(|e| matches!(e, aftermine_sim::Event::CommandRejected { .. }))
    );
}

#[test]
fn collective_cancellation_preserves_heads_and_repeated_clicks_use_updated_slots() {
    let mut game = factories(150);
    let ids = game.presentation.selection.buildings().to_vec();
    train(&mut game, 0);
    train(&mut game, 0);
    cancel_one(&mut game, UnitKind::Harvester);
    assert!(
        matches!(game.pending.last().unwrap().command, Command::CancelTrain { building, index: 1 } if building == ids[0])
    );
    assert_eq!(Production::inspect(&game.view()).selected.scrap, 50);
    train(&mut game, 1); // 75 scrap must still be refused.
    assert!(matches!(
        game.pending.last().unwrap().command,
        Command::CancelTrain { .. }
    ));
    cancel_one(&mut game, UnitKind::Harvester);
    train(&mut game, 1); // The second refund can now buy one Sentinel.
    assert!(matches!(
        game.pending.last().unwrap().command,
        Command::Train {
            kind: UnitKind::Sentinel,
            ..
        }
    ));
    cancel_one(&mut game, UnitKind::Harvester);
    let len = game.pending.len();
    cancel_one(&mut game, UnitKind::Harvester);
    assert_eq!(
        game.pending.len(),
        len,
        "an exhausted stale tile cancels nothing else"
    );
    assert!(
        !game
            .do_tick()
            .events
            .iter()
            .any(|e| matches!(e, aftermine_sim::Event::CommandRejected { .. }))
    );
    assert_eq!(
        game.state.building(ids[0]).unwrap().queue.front(),
        Some(&UnitKind::Sentinel)
    );
    assert!(game.state.building(ids[1]).unwrap().queue.is_empty());
}

#[test]
fn the_stop_square_empties_every_selected_queue_with_full_refunds() {
    let mut game = factories(5000);
    let ids = game.presentation.selection.buildings().to_vec();
    let stop = |game: &Game| {
        crate::panel::build_for_palette(&game.view(), &BindingMap::classic(), false)
            .and_then(|panel| panel.stop)
            .map(|card| card.action)
    };
    assert_eq!(stop(&game), None, "idle factories have nothing to stop");
    for slot in [0, 0, 1] {
        train(&mut game, slot);
    }
    game.do_tick();
    game.do_tick();
    assert!(game.state.player(game.presentation.human).scrap < 5000);
    assert!(
        ids.iter()
            .all(|id| game.state.building(*id).unwrap().queue.len() == 3)
    );
    assert!(
        game.state.building(ids[0]).unwrap().training_progress() > 0,
        "the head has started"
    );
    assert_eq!(stop(&game), Some(CardAction::ClearQueues));

    cancel_all(&mut game);
    assert!(
        !game
            .do_tick()
            .events
            .iter()
            .any(|e| matches!(e, aftermine_sim::Event::CommandRejected { .. }))
    );
    assert!(
        ids.iter()
            .all(|id| game.state.building(*id).unwrap().queue.is_empty())
    );
    assert_eq!(
        game.state.player(game.presentation.human).scrap,
        5000,
        "every job, the started heads included, is refunded in full"
    );
    assert_eq!(stop(&game), None);
}

#[test]
fn grouped_production_honors_foreign_ownership_tech_and_pending_elimination() {
    let mut game = factories(5000);
    let ids = game.presentation.selection.buildings().to_vec();
    let foreign = game
        .state
        .buildings()
        .iter()
        .find(|b| b.player != game.presentation.human)
        .unwrap()
        .id;
    game.presentation.selection.set_buildings(vec![foreign]);
    train(&mut game, 0);
    assert!(game.pending.is_empty());
    game.presentation.selection.set_buildings(ids);
    // Excavators need a standing Fabricator.
    let batch = Production::inspect(&game.view())
        .batch(slot(UnitKind::Excavator))
        .unwrap();
    assert!(batch.recipients.is_empty());
    assert!(batch.reason.unwrap().contains("standing"));
    game.issue(Command::Surrender);
    train(&mut game, 0);
    assert_eq!(game.pending.len(), 1);
}

#[test]
fn grouped_production_observes_pending_invalid_purchases_and_refunds_without_charging_twice() {
    let mut game = factories(50);
    let id = game.presentation.selection.buildings()[0];
    game.stage(PlayerCommand {
        player: game.presentation.human,
        command: Command::Train {
            building: id,
            kind: UnitKind::Condor,
        },
    });
    train(&mut game, 0);
    assert_eq!(Production::inspect(&game.view()).selected.scrap, 0);
    assert_eq!(
        Production::inspect(&game.view()).selected.buildings[0]
            .queue
            .len(),
        1
    );
    cancel_one(&mut game, UnitKind::Harvester);
    assert_eq!(Production::inspect(&game.view()).selected.scrap, 50);
}

#[test]
fn collective_rosters_fit_the_dock() {
    for kind in [
        BuildingKind::Foundry,
        BuildingKind::Fabricator,
        BuildingKind::Airworks,
        BuildingKind::Crucible,
    ] {
        assert!(
            kind.base_stats().produces.len() <= 8,
            "{kind:?} must retain access to every aggregate"
        );
    }
}
