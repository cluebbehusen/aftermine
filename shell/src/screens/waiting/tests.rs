use super::*;
use crate::tests::support::keystroke;
use aftermine_protocol::Key;
use macroquad::prelude::vec2;

fn absent(seat: u8, name: &str, seconds: u64) -> Absent {
    Absent {
        seat: PlayerId(seat),
        name: name.to_owned(),
        waited: Duration::from_secs(seconds),
    }
}

fn press(screen: &mut WaitingScreen, key: Key) -> Out {
    screen.update(&keystroke(key), &mut vec2(0.0, 0.0), &mut Vec::new())
}

#[test]
fn the_host_can_drop_each_absent_seat_and_everyone_can_open_the_menu() {
    let host = WaitingScreen::open(vec![absent(1, "Alex", 42), absent(2, "Sam", 5)], true);
    assert_eq!(
        host.view().items,
        [
            "Drop Alex",
            "Replace Alex with a bot",
            "Drop Sam",
            "Replace Sam with a bot",
            "Menu"
        ]
    );
    assert_eq!(host.subtitle(), "Alex and Sam · 0:42");
    assert_eq!(host.mode_name(), "waiting");

    let client = WaitingScreen::open(vec![absent(1, "Alex", 65)], false);
    assert_eq!(client.view().items, ["Menu"]);
    assert_eq!(client.subtitle(), "Alex · 1:05");
}

#[test]
fn dropping_asks_first_with_cancel_preselected() {
    let mut host = WaitingScreen::open(vec![absent(1, "Alex", 3)], true);
    assert_eq!(press(&mut host, Key::Enter), Out::Stay);
    assert_eq!(host.mode_name(), "confirm_drop");
    assert_eq!(host.view().title, "DROP ALEX?");
    assert_eq!(host.view().items, ["Cancel", "Drop Alex"]);
    assert_eq!(host.subtitle(), "Alex surrenders");
    assert_eq!(press(&mut host, Key::Enter), Out::Stay, "Cancel");
    assert_eq!(host.mode_name(), "waiting");

    press(&mut host, Key::Enter);
    assert_eq!(press(&mut host, Key::Escape), Out::Stay);
    assert_eq!(host.mode_name(), "waiting", "Escape backs out");

    press(&mut host, Key::Enter);
    press(&mut host, Key::Down);
    assert_eq!(press(&mut host, Key::Enter), Out::Drop(PlayerId(1)));
    assert_eq!(host.mode_name(), "waiting");
}

#[test]
fn escape_or_the_menu_row_opens_the_match_menu() {
    let mut client = WaitingScreen::open(vec![absent(1, "Alex", 3)], false);
    assert_eq!(press(&mut client, Key::Escape), Out::Menu);
    assert_eq!(press(&mut client, Key::Enter), Out::Menu);
}

#[test]
fn a_confirmation_for_a_seat_no_longer_waited_on_closes() {
    let mut host = WaitingScreen::open(vec![absent(1, "Alex", 3), absent(2, "Sam", 3)], true);
    press(&mut host, Key::Enter);
    assert_eq!(host.mode_name(), "confirm_drop");
    host.refresh(vec![absent(2, "Sam", 4)]);
    assert_eq!(host.mode_name(), "waiting");
    assert_eq!(
        host.view().items,
        ["Drop Sam", "Replace Sam with a bot", "Menu"]
    );
}

#[test]
fn the_same_seats_keep_the_cursor_as_the_wait_grows() {
    let mut host = WaitingScreen::open(vec![absent(1, "Alex", 3), absent(2, "Sam", 3)], true);
    press(&mut host, Key::Down);
    assert_eq!(host.view().selected, 1);
    host.refresh(vec![absent(1, "Alex", 70), absent(2, "Sam", 9)]);
    assert_eq!(host.view().selected, 1);
    assert_eq!(host.subtitle(), "Alex and Sam · 1:10");
}

#[test]
fn replacing_picks_a_difficulty_then_a_stance() {
    let mut host = WaitingScreen::open(vec![absent(1, "Alex", 3)], true);
    press(&mut host, Key::Down);
    assert_eq!(press(&mut host, Key::Enter), Out::Stay);
    assert_eq!(host.mode_name(), "replace_difficulty");
    assert_eq!(host.view().title, "REPLACE ALEX");
    assert_eq!(
        host.view().items,
        [
            "Scrapheap",
            "Salvage",
            "Standard",
            "Veteran",
            "Prime",
            "Cancel"
        ]
    );
    let default = BotDifficulty::ALL
        .iter()
        .position(|&difficulty| difficulty == BotDifficulty::default())
        .unwrap();
    assert_eq!(host.view().selected, default, "the usual rung is ready");
    press(&mut host, Key::Down);
    assert_eq!(press(&mut host, Key::Enter), Out::Stay);
    assert_eq!(host.mode_name(), "replace_stance");
    assert_eq!(
        host.view().items,
        ["Turtle", "Balanced", "Aggressive", "Cancel"]
    );
    assert_eq!(
        press(&mut host, Key::Enter),
        Out::Replace(
            PlayerId(1),
            BotDifficulty::ALL[default + 1],
            BotStance::default()
        )
    );
    assert_eq!(host.mode_name(), "waiting");
}

#[test]
fn cancelling_or_escaping_a_replacement_returns_to_the_rows() {
    let mut host = WaitingScreen::open(vec![absent(1, "Alex", 3)], true);
    press(&mut host, Key::Down);
    press(&mut host, Key::Enter);
    assert_eq!(press(&mut host, Key::Escape), Out::Stay);
    assert_eq!(host.mode_name(), "waiting");

    press(&mut host, Key::Down);
    press(&mut host, Key::Enter);
    press(&mut host, Key::Enter);
    assert_eq!(host.mode_name(), "replace_stance");
    let default = BotStance::ALL
        .iter()
        .position(|&stance| stance == BotStance::default())
        .unwrap();
    for _ in default..BotStance::ALL.len() {
        press(&mut host, Key::Down);
    }
    assert_eq!(press(&mut host, Key::Enter), Out::Stay, "Cancel");
    assert_eq!(host.mode_name(), "waiting");
}
