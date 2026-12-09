use super::*;
use crate::numeric::Fit;
use crate::tests::support::own_building;
use aftermine_sim::Scenario;
use macroquad::prelude::vec2;

pub(crate) fn fixture(kind: BuildingKind, tiers: &[u8], scrap: u32) -> Game {
    let mut scenario = Scenario::from_json(r#"{
        "name":"Building actions", "map":["........................................", "........................................",
          "..1.................................2...", "........................................",
          "........................................", "........................................",
          "........................................", "........................................",
          "........................................", "........................................",
          "........................................", "........................................"],
        "players":[{"name":"You","scrap":0,"bot":false},
                   {"name":"Target","scrap":0,"bot":true}],
        "units":[], "buildings":[]
    }"#).unwrap();
    scenario.players[0].scrap = scrap;
    for (i, _) in tiers.iter().enumerate() {
        scenario
            .buildings
            .push(aftermine_sim::scenario::BuildingSpec {
                player: 0,
                kind,
                x: 8 + 3 * i.fit::<i32>(),
                y: 5,
            });
    }
    for (i, kind) in [BuildingKind::Fabricator, BuildingKind::Crucible]
        .into_iter()
        .enumerate()
    {
        scenario
            .buildings
            .push(aftermine_sim::scenario::BuildingSpec {
                player: 0,
                kind,
                x: 3 + 4 * i.fit::<i32>(),
                y: 8,
            });
    }
    let mut game = Game::with_viewport(scenario, vec2(1280.0, 800.0)).unwrap();
    game.presentation.selection.set_buildings(
        game.state
            .buildings()
            .iter()
            .filter(|b| b.player == game.presentation.human && b.kind == kind && b.anchor.y == 5)
            .map(|b| b.id)
            .collect(),
    );
    let mut json = serde_json::to_value(&*game.state).unwrap();
    for (id, &tier) in game.presentation.selection.buildings().iter().zip(tiers) {
        let b = json["buildings"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|b| b["id"] == serde_json::json!(id))
            .unwrap();
        b["tier"] = tier.into();
        b["hp"] = kind.tier_stats(tier).max_hp.into();
    }
    *game.state = serde_json::from_value(json).unwrap();
    game.state.validate_invariants().unwrap();
    game
}

fn assert_accepted(game: &mut Game) {
    let events = game.do_tick().events;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, aftermine_sim::Event::CommandRejected { .. })),
        "{events:?}"
    );
    game.state.validate_invariants().unwrap();
}

#[test]
fn mixed_tiers_advance_once_and_skip_max_tier_with_pending_input() {
    for (kind, tiers, cost) in [
        (BuildingKind::Reclaimer, vec![0, 0, 0, 1, 1, 1], 900),
        (BuildingKind::Turret, vec![0, 1, 2], 450),
        (BuildingKind::FlakTurret, vec![0, 1], 120),
        (BuildingKind::Array, vec![0, 1], 150),
    ] {
        let mut game = fixture(kind, &tiers, 5000);
        let before = game.state.hash();
        let ids = game.presentation.selection.buildings().to_vec();
        let batch = SelectedBuildings::inspect(&game.view())
            .upgrade_batch()
            .unwrap();
        assert_eq!(batch.cost, cost);
        let expected: Vec<_> = ids
            .iter()
            .zip(&tiers)
            .filter(|(_, tier)| kind.upgrade_from(**tier).is_some())
            .map(|(&id, _)| id)
            .collect();
        assert_eq!(batch.recipients, expected);
        upgrade(&mut game);
        upgrade(&mut game);
        assert_eq!(game.pending.len(), expected.len());
        assert_eq!(
            game.state.hash(),
            before,
            "previews cannot advance the match"
        );
        assert_accepted(&mut game);
        for (id, tier) in ids.iter().zip(tiers) {
            let b = game.state.building(*id).unwrap();
            assert_eq!(b.tier, (tier + 1).min(kind.tiers().len().fit::<u8>() - 1));
            assert_eq!(b.built(), !expected.contains(id));
        }
    }
}

#[test]
fn funding_and_prerequisites_are_per_recipient_in_canonical_order() {
    let mut game = fixture(BuildingKind::Turret, &[1, 0, 0], 200);
    let ids = game.presentation.selection.buildings().to_vec();
    let foreign = game
        .state
        .buildings()
        .iter()
        .find(|b| b.player != game.presentation.human)
        .unwrap()
        .id;
    game.presentation.selection.set_buildings(vec![
        ids[2],
        foreign,
        ids[1],
        ids[0],
        ids[1],
        BuildingId(u32::MAX),
    ]);
    let batch = SelectedBuildings::inspect(&game.view())
        .upgrade_batch()
        .unwrap();
    assert_eq!(
        batch.recipients,
        vec![ids[1]],
        "unaffordable earlier tier must not block a cheaper upgrade"
    );
    upgrade(&mut game);
    assert_eq!(game.pending.len(), 1);
    assert_accepted(&mut game);

    let mut game = fixture(BuildingKind::Turret, &[0, 1], 1000);
    let crucible = own_building(&game, BuildingKind::Crucible);
    let mut json = serde_json::to_value(&*game.state).unwrap();
    json["buildings"]
        .as_array_mut()
        .unwrap()
        .retain(|b| b["id"] != serde_json::json!(crucible));
    *game.state = serde_json::from_value(json).unwrap();
    game.state.validate_invariants().unwrap();
    let batch = SelectedBuildings::inspect(&game.view())
        .upgrade_batch()
        .unwrap();
    assert_eq!(
        batch.recipients,
        vec![game.presentation.selection.buildings()[0]]
    );
    assert!(batch.reason.unwrap().contains("Crucible"));
    upgrade(&mut game);
    assert_accepted(&mut game);
}

#[test]
fn pending_purchases_refunds_invalid_commands_and_surrender_share_one_preview() {
    let mut game = fixture(BuildingKind::Reclaimer, &[0, 0], 600);
    let home = game.view().own_foundries().next().unwrap().id;
    game.issue(Command::Train {
        building: home,
        kind: aftermine_sim::UnitKind::Harvester,
    });
    assert_eq!(
        SelectedBuildings::inspect(&game.view())
            .upgrade_batch()
            .unwrap()
            .recipients
            .len(),
        1
    );
    game.issue(Command::CancelTrain {
        building: home,
        index: 0,
    });
    game.issue(Command::UpgradeBuilding {
        building: BuildingId(u32::MAX),
    });
    assert_eq!(
        SelectedBuildings::inspect(&game.view())
            .upgrade_batch()
            .unwrap()
            .recipients
            .len(),
        2
    );
    game.pending.pop();
    upgrade(&mut game);
    assert_accepted(&mut game);

    let mut game = fixture(BuildingKind::Turret, &[0], 1000);
    game.issue(Command::Surrender);
    upgrade(&mut game);
    stop_or_scrap(&mut game);
    assert_eq!(game.pending.len(), 1);
}

#[test]
fn pending_upgrades_and_cancellations_leave_only_live_defense_recipients() {
    let mut game = fixture(BuildingKind::Turret, &[0, 0, 2], 1000);
    let ids = game.presentation.selection.buildings().to_vec();
    game.issue(Command::UpgradeBuilding { building: ids[0] });
    stop_or_scrap(&mut game);
    assert!(
        matches!(&game.pending.last().unwrap().command, Command::ClearFocus { buildings } if buildings == &ids[1..])
    );
    assert_accepted(&mut game);
}

#[test]
fn a_group_cancels_only_its_upgrades_for_their_full_price() {
    let mut game = fixture(BuildingKind::Turret, &[0, 0, 1], 1000);
    let ids = game.presentation.selection.buildings().to_vec();
    game.issue(Command::UpgradeBuilding { building: ids[0] });
    game.issue(Command::UpgradeBuilding { building: ids[2] });
    assert_accepted(&mut game);
    let bank = game.state.player(game.presentation.human).scrap;

    let selected = SelectedBuildings::inspect(&game.view());
    let card = selected
        .cards(&BindingMap::classic())
        .into_iter()
        .find(|card| card.action == CardAction::CancelUpgrades)
        .expect("a group with upgrades under way offers their cancel");
    assert_eq!(card.title, "Cancel 2 upgrades");
    assert!(card.hotkey.is_empty(), "X clears the built Turret's target");
    assert_eq!(
        card.desc,
        ["Put them back to work right away and get all 450 scrap back."]
    );

    cancel_upgrades(&mut game);
    cancel_upgrades(&mut game);
    assert_eq!(game.pending.len(), 2, "a staged cancel is not repeated");
    assert_accepted(&mut game);
    let tiers: Vec<_> = ids
        .iter()
        .map(|&id| {
            let b = game.state.building(id).unwrap();
            (b.built(), b.tier)
        })
        .collect();
    assert_eq!(tiers, [(true, 0), (true, 0), (true, 1)]);
    assert_eq!(game.state.player(game.presentation.human).scrap, bank + 450);
}

#[test]
fn group_site_cancellation_skips_completed_and_committed_upgrades() {
    let mut game = fixture(BuildingKind::Turret, &[0, 0, 0], 1000);
    let ids = game.presentation.selection.buildings().to_vec();
    let mut json = serde_json::to_value(&*game.state).unwrap();
    let site = json["buildings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|b| b["id"] == serde_json::json!(ids[1]))
        .unwrap();
    site["phase"] = serde_json::json!({"phase": "site", "progress": 1});
    site["hp"] =
        aftermine_sim::stats::site_start_hp(BuildingKind::Turret.base_stats().max_hp).into();
    *game.state = serde_json::from_value(json).unwrap();
    game.state.validate_invariants().unwrap();
    game.issue(Command::UpgradeBuilding { building: ids[0] });
    stop_or_scrap(&mut game);
    assert!(
        matches!(&game.pending.last().unwrap().command, Command::ClearFocus { buildings } if buildings == &[ids[2]])
    );
    scrap_sites(&mut game);
    scrap_sites(&mut game);
    assert_eq!(
        game.pending
            .iter()
            .filter(|pc| matches!(pc.command, Command::Cancel { .. }))
            .count(),
        1
    );
    assert_eq!(
        game.presentation.selection.buildings(),
        vec![ids[0], ids[2]]
    );
    assert_accepted(&mut game);
    assert!(game.state.building(ids[1]).is_none());
    assert!(!game.state.building(ids[0]).unwrap().built());
}

#[test]
fn every_building_inherits_single_and_group_actions_from_capabilities() {
    let game = fixture(BuildingKind::Turret, &[0, 0], 10000);
    let original = SelectedBuildings::inspect(&game.view());
    for kind in BuildingKind::ALL {
        for count in [1, 2] {
            let mut selected = original.clone();
            selected.buildings.truncate(count);
            selected.tech = BuildingKind::ALL.iter().map(|kind| (*kind, 0)).collect();
            for b in &mut selected.buildings {
                b.kind = kind;
            }
            let cards = selected.cards(&BindingMap::classic());
            let has = |action| cards.iter().any(|c| c.action == action && c.enabled);
            assert_eq!(
                has(CardAction::Upgrade),
                kind.upgrade_from(0).is_some(),
                "{kind:?} x {count}"
            );
            assert!(
                !has(CardAction::Dispatch(Action::StopOrScrap)),
                "Stop lives on the dock"
            );
            assert_eq!(
                has(CardAction::ArmRally),
                !kind.base_stats().produces.is_empty()
            );
            let production = crate::production::Production::from_selected(selected.clone());
            assert_eq!(
                production.homogeneous(),
                !kind.base_stats().produces.is_empty()
            );
            if let Some(batch) = production.batch(0) {
                assert_eq!(batch.recipients.len(), count);
            }
            for b in &mut selected.buildings {
                b.phase = aftermine_sim::BuildingPhase::Site { progress: 0 };
            }
            assert!(
                selected
                    .cards(&BindingMap::classic())
                    .iter()
                    .any(|c| c.action == CardAction::ScrapSites)
            );
        }
    }
}

#[test]
fn the_scrap_card_counts_its_sites_and_names_x_only_where_x_scraps() {
    let game = fixture(BuildingKind::Turret, &[0, 0, 0], 10000);
    let factory = *BuildingKind::ALL
        .iter()
        .find(|kind| !kind.base_stats().produces.is_empty())
        .expect("a kind that trains");
    let mut selected = SelectedBuildings::inspect(&game.view());
    selected.tech = BuildingKind::ALL.iter().map(|kind| (*kind, 0)).collect();
    for b in &mut selected.buildings {
        b.kind = factory;
    }
    selected.buildings[1].phase = aftermine_sim::BuildingPhase::Site { progress: 0 };
    let scrap = |selected: &SelectedBuildings| {
        selected
            .cards(&BindingMap::classic())
            .into_iter()
            .find(|card| card.action == CardAction::ScrapSites)
            .expect("a Scrap card")
    };
    let card = scrap(&selected);
    assert_eq!(card.title, "Scrap site");
    assert!(
        !Action::StopOrScrap.available(crate::action::Context::Production),
        "premise: a selection with a producer reads keys as production"
    );
    assert_eq!(card.hotkey, "", "X does nothing beside a factory");

    for b in &mut selected.buildings {
        b.phase = aftermine_sim::BuildingPhase::Site { progress: 0 };
    }
    let card = scrap(&selected);
    assert_eq!(card.title, "Scrap 3 sites");
    assert_eq!(card.hotkey, "X");
}

#[test]
fn a_deep_bore_waits_for_a_foundry_in_reach() {
    let game = fixture(BuildingKind::Extractor, &[0], 1_000);
    let mut selected = SelectedBuildings::inspect(&game.view());
    assert_eq!(
        selected.upgrade_batch().unwrap().recipients.len(),
        1,
        "the home Foundry supports the Extractor"
    );
    selected.foundries.clear();
    let batch = selected.upgrade_batch().unwrap();
    assert!(batch.recipients.is_empty());
    assert_eq!(
        batch.reason.as_deref(),
        Some("needs a Foundry within 8 tiles")
    );
}

/// Loads every selected magazine to capacity, as finished assembly does.
fn load_selected(game: &mut Game) {
    let mut json = serde_json::to_value(&*game.state).unwrap();
    for id in game.presentation.selection.buildings() {
        let b = json["buildings"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|b| b["id"] == serde_json::json!(id))
            .unwrap();
        let kind: BuildingKind = serde_json::from_value(b["kind"].clone()).unwrap();
        b["magazine"]["loaded"] = kind.magazine().unwrap().capacity.into();
    }
    *game.state = serde_json::from_value(json).unwrap();
}

#[test]
fn a_spire_offers_its_strike_only_while_loaded_and_a_full_magazine_refuses_an_order() {
    let mut game = fixture(BuildingKind::Spire, &[0], 2000);
    let bindings = BindingMap::classic();
    let card = |game: &Game, title: &str| {
        SelectedBuildings::inspect(&game.view())
            .cards(&bindings)
            .into_iter()
            .find(|card| card.title == title)
            .unwrap_or_else(|| panic!("no {title} card"))
    };
    assert!(!card(&game, "Launch").enabled, "nothing to launch yet");
    assert!(card(&game, "Order").enabled);
    assert_eq!(
        card(&game, "Order").icon,
        CardIcon::Round(BuildingKind::Spire)
    );
    assert!(!card(&game, "Cancel").enabled);
    assert_eq!(
        card(&game, "Autofill: off").action,
        CardAction::Dispatch(Action::ToggleAutofill)
    );
    load_selected(&mut game);
    assert!(card(&game, "Launch (1 loaded)").enabled);
    assert!(!card(&game, "Order").enabled, "one warhead fills a Spire");
    let selected = SelectedBuildings::inspect(&game.view());
    assert_eq!(
        selected.ready_silos(),
        game.presentation.selection.buildings()
    );
    assert!(matches!(
        selected.autofill_toggle(),
        Some(Command::SetAutofill { enabled: true, .. })
    ));
}

#[test]
fn an_order_the_bank_cannot_pay_is_refused_with_its_price() {
    let cost = BuildingKind::Spire.magazine().unwrap().round_cost;
    let game = fixture(BuildingKind::Spire, &[0], cost - 1);
    let selected = SelectedBuildings::inspect(&game.view());
    let expected = format!("needs {cost} scrap");
    assert_eq!(selected.round_order(), Err(expected.clone()));
    let order = selected
        .cards(&BindingMap::classic())
        .into_iter()
        .find(|card| card.title == "Order")
        .unwrap();
    assert!(!order.enabled);
    assert_eq!(order.why, Some(expected));
    let funded = fixture(BuildingKind::Spire, &[0], cost);
    assert_eq!(
        SelectedBuildings::inspect(&funded.view()).round_order(),
        Ok(funded.presentation.selection.buildings()[0])
    );
}

#[test]
fn a_lattice_orders_into_the_emptiest_battery_and_cancels_the_busiest() {
    let mut game = fixture(BuildingKind::Lattice, &[0, 0], 2000);
    // Both start with autofill on.
    let selected = SelectedBuildings::inspect(&game.view());
    assert!(matches!(
        selected.autofill_toggle(),
        Some(Command::SetAutofill { enabled: false, .. })
    ));
    let ids = game.presentation.selection.buildings().to_vec();
    assert_eq!(selected.round_recipient(), Some(ids[0]));
    assert!(selected.round_cancel().is_none());
    load_selected(&mut game);
    assert_eq!(
        SelectedBuildings::inspect(&game.view()).round_recipient(),
        None,
        "two full batteries take no order"
    );

    let mut game = fixture(BuildingKind::Lattice, &[0, 0], 2000);
    // Each battery autofills its first interceptor; the second takes another.
    assert_accepted(&mut game);
    game.issue(Command::OrderRound { building: ids[1] });
    assert_accepted(&mut game);
    let cancel = SelectedBuildings::inspect(&game.view()).round_cancel();
    assert!(
        matches!(cancel, Some(Command::CancelRound { building, index: 1 }) if building == ids[1]),
        "the hotkey refunds the busiest battery's latest round: {cancel:?}"
    );
}

#[test]
fn stop_calls_off_an_armed_spire_selected_with_other_buildings() {
    let mut game = fixture(BuildingKind::Spire, &[0], 2000);
    load_selected(&mut game);
    let spire = game.presentation.selection.buildings()[0];
    game.issue(Command::Launch {
        building: spire,
        // Behind the deck, which starts facing the map's centre.
        target: chassis::grid::TilePos::new(0, 11),
    });
    assert_accepted(&mut game);
    let fabricator = own_building(&game, BuildingKind::Fabricator);
    game.presentation
        .selection
        .set_buildings([game.presentation.selection.buildings(), &[fabricator]].concat());
    stop_or_scrap(&mut game);
    assert!(
        matches!(
            &game.pending.last().unwrap().command,
            Command::ClearFocus { buildings } if buildings == &[spire]
        ),
        "{:?}",
        game.pending
    );
}

/// Selected loaded Spires whose decks face `headings`, in selection order.
fn spires_facing(headings: &[u8]) -> Game {
    let mut game = fixture(BuildingKind::Spire, &vec![0; headings.len()], 0);
    load_selected(&mut game);
    let mut json = serde_json::to_value(&*game.state).unwrap();
    for (id, &heading) in game.presentation.selection.buildings().iter().zip(headings) {
        let b = json["buildings"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|b| b["id"] == serde_json::json!(id))
            .unwrap();
        b["launcher"]["heading"] = heading.into();
    }
    *game.state = serde_json::from_value(json).unwrap();
    game.state.validate_invariants().unwrap();
    game
}

#[test]
fn a_salvo_fires_the_decks_that_turn_least_then_the_lowest_ids() {
    // Heading 0 faces east, 64 south, 128 west.
    let game = spires_facing(&[128, 0, 64, 0]);
    let ids = game.presentation.selection.buildings().to_vec();
    let east = TilePos::new(38, 6);
    let selected = SelectedBuildings::inspect(&game.view());
    let sorted = |mut ids: Vec<BuildingId>| {
        ids.sort_unstable();
        ids
    };
    assert_eq!(sorted(selected.salvo(east, 2)), vec![ids[1], ids[3]]);
    assert_eq!(
        sorted(selected.salvo(east, 3)),
        vec![ids[1], ids[2], ids[3]]
    );
    assert_eq!(
        selected.salvo(east, 9).len(),
        4,
        "a salvo never exceeds the ready"
    );
    let west = TilePos::new(0, 6);
    assert_eq!(selected.salvo(west, 1), vec![ids[0]]);
    // A Spire already turning to fire is not ready for the next salvo.
    let mut game = game;
    game.issue(Command::Launch {
        building: ids[0],
        target: west,
    });
    let selected = SelectedBuildings::inspect(&game.view());
    assert_eq!(selected.ready_silos(), ids[1..].to_vec());
    assert_eq!(selected.salvo(west, 1).len(), 1);
    assert_ne!(selected.salvo(west, 1), vec![ids[0]]);
    assert_eq!(selected.silos(), ids, "it still belongs to the strike");
}

#[test]
fn fill_buys_every_empty_slot_emptiest_first_while_scrap_lasts() {
    let cost = BuildingKind::Spire.magazine().unwrap().round_cost;
    let mut game = fixture(BuildingKind::Spire, &[0, 0, 0], 2 * cost);
    let ids = game.presentation.selection.buildings().to_vec();
    game.presentation.selection.set_buildings(vec![ids[1]]);
    load_selected(&mut game);
    game.presentation.selection.set_buildings(ids.clone());
    let fill = SelectedBuildings::inspect(&game.view()).fill().unwrap();
    assert_eq!(fill.wanted, 2);
    assert_eq!(fill.recipients, vec![ids[0], ids[2]]);
    assert_eq!(fill.cost, 2 * cost);
    fill_rounds(&mut game);
    assert_accepted(&mut game);
    assert_eq!(
        SelectedBuildings::inspect(&game.view())
            .fill()
            .unwrap()
            .wanted,
        0
    );

    // Two empty batteries take turns, as repeated Orders would, until the
    // bank runs out.
    let cost = BuildingKind::Lattice.magazine().unwrap().round_cost;
    let mut game = fixture(BuildingKind::Lattice, &[0, 0], 3 * cost);
    let ids = game.presentation.selection.buildings().to_vec();
    let fill = SelectedBuildings::inspect(&game.view()).fill().unwrap();
    assert_eq!(fill.wanted, 4);
    assert_eq!(fill.recipients, vec![ids[0], ids[1], ids[0]]);
    fill_rounds(&mut game);
    assert_eq!(
        game.presentation.toasts.last().map(|t| t.text.as_str()),
        Some("Ordered 3 of 4 interceptors: out of scrap")
    );
    assert_accepted(&mut game);
}

#[test]
fn the_order_card_offers_fill_only_while_more_than_one_slot_is_empty() {
    let bindings = BindingMap::classic();
    let order = |game: &Game| {
        SelectedBuildings::inspect(&game.view())
            .cards(&bindings)
            .into_iter()
            .find(|card| card.title == "Order")
            .unwrap()
    };
    let cost = BuildingKind::Spire.magazine().unwrap().round_cost;
    let game = fixture(BuildingKind::Spire, &[0, 0, 0], 2 * cost);
    let card = order(&game);
    assert_eq!(card.hold, Some(CardAction::FillRounds));
    assert!(
        card.desc
            .iter()
            .any(|line| line.contains("3 warheads, 1800 scrap")),
        "{:?}",
        card.desc
    );
    let fill = SelectedBuildings::inspect(&game.view())
        .fill_card()
        .unwrap();
    assert_eq!(fill.title, "Fill 2/3", "the bank covers two");
    assert_eq!(fill.cost, Some(2 * cost));
    assert_eq!(fill.action, CardAction::Dispatch(Action::OrderRound));
    let lone = fixture(BuildingKind::Spire, &[0], cost);
    assert_eq!(order(&lone).hold, None, "one empty slot is just an Order");
    assert!(
        SelectedBuildings::inspect(&lone.view())
            .fill_card()
            .is_none()
    );
}

#[test]
fn a_magazine_group_counts_its_rounds_and_its_buildings() {
    let mut game = fixture(BuildingKind::Spire, &[0, 0, 0], 2000);
    let ids = game.presentation.selection.buildings().to_vec();
    game.presentation.selection.set_buildings(vec![ids[0]]);
    load_selected(&mut game);
    game.presentation.selection.set_buildings(ids.clone());
    game.issue(Command::OrderRound { building: ids[1] });
    assert_eq!(
        SelectedBuildings::inspect(&game.view())
            .ammunition()
            .as_deref(),
        Some("Warheads: 1 loaded \u{b7} 1 building \u{b7} 1 empty")
    );
    game.issue(Command::Launch {
        building: ids[0],
        target: chassis::grid::TilePos::new(0, 11),
    });
    assert_eq!(
        SelectedBuildings::inspect(&game.view())
            .ammunition()
            .as_deref(),
        Some("Warheads: 0 loaded \u{b7} 1 firing \u{b7} 1 building \u{b7} 1 empty")
    );
    let lattices = fixture(BuildingKind::Lattice, &[0, 0], 0);
    assert_eq!(
        SelectedBuildings::inspect(&lattices.view())
            .ammunition()
            .as_deref(),
        Some("Interceptors: 0 loaded \u{b7} 0 building \u{b7} 4 empty")
    );
    let turrets = fixture(BuildingKind::Turret, &[0, 0], 0);
    assert_eq!(
        SelectedBuildings::inspect(&turrets.view()).ammunition(),
        None
    );
}
