use super::*;
use crate::name::PlayerName;
use crate::visit::{Visit, VisitEnd, VisitEvent};
use crate::{ClientMessage, HostEvent, Token, reports_hash};
use aftermine_sim::Tick;

const HOST: PlayerId = PlayerId(0);
const A: PlayerId = PlayerId(1);
const B: PlayerId = PlayerId(2);
const COMMIT: &str = "abc";

/// A dev build of `commit`.
fn dev(commit: &str) -> Build {
    Build {
        commit: commit.to_owned(),
        release: false,
    }
}

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn token(seat: PlayerId) -> Token {
    Token::new(0x100 + u128::from(seat.0))
}

fn session() -> HostSession {
    HostSession::new(HOST, &[A, B], secs(0)).with_tokens(vec![(A, token(A)), (B, token(B))])
}

fn desk() -> Desk {
    Desk::new(&dev(COMMIT))
}

/// Runs the host `ticks` ticks with every client acknowledging.
fn play(session: &mut HostSession, ticks: Tick, now: Duration) {
    for _ in 0..ticks {
        let batch = session.seal(now).expect("nobody holds the match");
        session.publish(&batch);
        session.executed(|| 7);
        let tick = session.tick();
        for seat in [A, B] {
            let ack = ClientMessage::Ack {
                tick,
                hash: reports_hash(tick).then_some(7),
            };
            session.receive(seat, &ack.encode(), now);
        }
    }
    session.take_outgoing();
}

/// A visitor at the desk and the visit on the other end.
struct Call {
    desk: Desk,
    visit: Visit,
    visitor: VisitorId,
    heard: Vec<VisitEvent>,
    ended: Option<VisitEnd>,
    events: Vec<DeskEvent>,
}

impl Call {
    fn new(desk: Desk, visit: Visit, now: Duration) -> Self {
        let mut desk = desk;
        let visitor = desk.connected(now);
        Self {
            desk,
            visit,
            visitor,
            heard: Vec::new(),
            ended: None,
            events: Vec::new(),
        }
    }

    /// Moves lines both ways until none are left.
    fn settle(&mut self, session: &mut HostSession, now: Duration) {
        loop {
            self.events.extend(self.desk.poll(session, now));
            let mut moved = false;
            for line in self.visit.take_outgoing() {
                moved = true;
                self.desk.receive(session, self.visitor, &line, now);
            }
            for (visitor, line) in self.desk.take_outgoing() {
                assert_eq!(visitor, self.visitor);
                if self.ended.is_some() {
                    continue;
                }
                moved = true;
                match self.visit.receive(&line, now) {
                    Ok(Some(event)) => self.heard.push(event),
                    Ok(None) => {}
                    Err(end) => self.ended = Some(end),
                }
            }
            if !moved {
                return;
            }
        }
    }
}

#[test]
fn a_probe_hears_whether_its_seat_is_still_in_play() {
    let mut session = session();
    session.disconnected(A, secs(1));
    let mut call = Call::new(
        desk(),
        Visit::probe(&dev(COMMIT), token(A), secs(1)),
        secs(1),
    );
    call.settle(&mut session, secs(1));
    assert_eq!(call.heard, [VisitEvent::Waiting]);
    assert_eq!(
        call.events,
        [DeskEvent::Done {
            visitor: call.visitor
        }]
    );
    assert!(session.waiting(), "a probe changes nothing");

    session.drop_seat(A);
    let mut call = Call::new(
        desk(),
        Visit::probe(&dev(COMMIT), token(A), secs(1)),
        secs(1),
    );
    call.settle(&mut session, secs(1));
    assert_eq!(call.ended, Some(VisitEnd::Gone(GoneReason::SeatTaken)));

    let mut call = Call::new(
        desk(),
        Visit::probe(&dev(COMMIT), Token::new(1), secs(1)),
        secs(1),
    );
    call.settle(&mut session, secs(1));
    assert_eq!(
        call.ended,
        Some(VisitEnd::Gone(GoneReason::Over)),
        "an unknown token"
    );

    session.conclude();
    let mut call = Call::new(
        desk(),
        Visit::probe(&dev(COMMIT), token(B), secs(1)),
        secs(1),
    );
    call.settle(&mut session, secs(1));
    assert_eq!(
        call.ended,
        Some(VisitEnd::Gone(GoneReason::Over)),
        "the match ended"
    );
}

#[test]
fn a_rejoining_client_restores_the_match_and_takes_its_seat_back() {
    let mut session = session();
    play(&mut session, 30, secs(0));
    session.disconnected(A, secs(1));
    session.poll(secs(1));
    let mut call = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(1)),
        secs(1),
    );
    call.settle(&mut session, secs(1));
    assert_eq!(
        call.events,
        [DeskEvent::Snapshot {
            visitor: call.visitor,
            seat: A
        }]
    );
    assert!(session.waiting() && session.is_rejoining(A));
    let snapshot: Vec<u8> = (0..1000u32).map(|byte| byte.to_le_bytes()[0]).collect();
    let tick = session.tick();
    call.desk
        .send_snapshot(&mut session, call.visitor, tick, 77, &snapshot, secs(2));
    call.events.clear();
    call.settle(&mut session, secs(2));
    assert_eq!(
        call.heard,
        [VisitEvent::Snapshot {
            seat: A,
            tick: 30,
            bytes: snapshot
        }]
    );
    call.visit.ready(77);
    call.settle(&mut session, secs(3));
    assert_eq!(
        call.events,
        [DeskEvent::Admitted {
            visitor: call.visitor,
            seat: A
        }]
    );
    assert_eq!(call.heard.last(), Some(&VisitEvent::Go));
    assert!(call.desk.visitors.is_empty());
    assert!(!session.waiting());

    // The new connection acknowledges from the snapshot's tick.
    session.receive(B, &ClientMessage::Heartbeat.encode(), secs(3));
    play(&mut session, 25, secs(3));
    assert!(
        session.poll(secs(3)).is_empty(),
        "hash reports still check out"
    );
}

#[test]
fn a_rejoin_replaces_a_connection_the_host_still_trusts() {
    let mut session = session();
    let mut call = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
        secs(0),
    );
    call.settle(&mut session, secs(0));
    assert!(session.is_rejoining(A));
    assert_eq!(session.poll(secs(0)), [HostEvent::Lost { seat: A }]);
    session.receive(A, &ClientMessage::Heartbeat.encode(), secs(0));
    assert!(
        session.is_rejoining(A),
        "the old connection's lines are ignored"
    );
}

#[test]
fn a_restore_that_disagrees_or_stalls_leaves_the_match_waiting() {
    let mut session = session();
    session.disconnected(A, secs(0));
    let mut call = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
        secs(0),
    );
    call.settle(&mut session, secs(0));
    let tick = session.tick();
    call.desk
        .send_snapshot(&mut session, call.visitor, tick, 77, &[1, 2, 3], secs(0));
    call.settle(&mut session, secs(0));
    call.visit.ready(78);
    call.settle(&mut session, secs(0));
    assert_eq!(
        call.events.last(),
        Some(&DeskEvent::Done {
            visitor: call.visitor
        })
    );
    assert!(session.waiting() && !session.is_rejoining(A));

    let mut call = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(1)),
        secs(1),
    );
    call.settle(&mut session, secs(1));
    let tick = session.tick();
    call.desk
        .send_snapshot(&mut session, call.visitor, tick, 77, &[1, 2, 3], secs(1));
    call.settle(&mut session, secs(1));
    assert!(session.is_rejoining(A));
    let events = call.desk.poll(&mut session, secs(1) + START_TIMEOUT);
    assert_eq!(
        events,
        [DeskEvent::Done {
            visitor: call.visitor
        }]
    );
    assert!(session.waiting() && !session.is_rejoining(A));
}

#[test]
fn a_connection_closed_mid_restore_leaves_the_match_waiting() {
    let mut session = session();
    session.disconnected(A, secs(0));
    let mut call = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
        secs(0),
    );
    call.settle(&mut session, secs(0));
    let tick = session.tick();
    call.desk
        .send_snapshot(&mut session, call.visitor, tick, 77, &[1, 2, 3], secs(0));
    call.settle(&mut session, secs(0));
    assert!(session.is_rejoining(A), "premise: the restore is under way");
    call.desk.disconnected(&mut session, call.visitor);
    assert!(session.waiting() && !session.is_rejoining(A));
    assert!(call.desk.visitors.is_empty());
    assert_eq!(
        call.desk.poll(&mut session, secs(0) + START_TIMEOUT),
        [],
        "nothing is left to time out"
    );
}

#[test]
fn a_second_rejoin_for_a_seat_turns_the_first_visitor_away() {
    let mut session = session();
    session.disconnected(A, secs(0));
    let mut first = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
        secs(0),
    );
    first.settle(&mut session, secs(0));
    assert!(session.is_rejoining(A), "premise: the first rejoin began");
    let mut second = Call::new(
        first.desk,
        Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
        secs(0),
    );
    second.settle(&mut session, secs(0));
    assert_eq!(
        second.events,
        [
            DeskEvent::Done {
                visitor: first.visitor
            },
            DeskEvent::Snapshot {
                visitor: second.visitor,
                seat: A
            },
        ]
    );
    assert!(session.waiting() && session.is_rejoining(A));
    let visitors: Vec<VisitorId> = second.desk.visitors.iter().map(|v| v.id).collect();
    assert_eq!(visitors, [second.visitor]);
}

#[test]
fn a_seat_dropped_mid_rejoin_turns_the_visitor_away() {
    let mut session = session();
    session.disconnected(A, secs(0));
    let mut call = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
        secs(0),
    );
    call.settle(&mut session, secs(0));
    session.drop_seat(A);
    call.settle(&mut session, secs(0));
    assert_eq!(call.ended, Some(VisitEnd::Gone(GoneReason::SeatTaken)));
    assert_eq!(
        call.events.last(),
        Some(&DeskEvent::Done {
            visitor: call.visitor
        })
    );
}

#[test]
fn newcomers_other_builds_and_idlers_are_turned_away() {
    let mut session = session();
    let mut desk = desk();
    let newcomer = desk.connected(secs(0));
    desk.take_outgoing();
    desk.receive(
        &mut session,
        newcomer,
        &JoinMessage::hello(&dev(COMMIT)).encode(),
        secs(0),
    );
    let name = PlayerName::new("Sam").unwrap();
    desk.receive(
        &mut session,
        newcomer,
        &JoinMessage::Introduce {
            name,
            install: crate::InstallId::new(1),
        }
        .encode(),
        secs(0),
    );
    assert_eq!(
        desk.take_outgoing(),
        [(newcomer, LobbyMessage::Underway.encode())]
    );

    let stranger = desk.connected(secs(0));
    desk.receive(
        &mut session,
        stranger,
        &JoinMessage::hello(&dev("zzz")).encode(),
        secs(0),
    );
    let idler = desk.connected(secs(0));
    let oversized = "x".repeat(MAX_JOIN_LINE_BYTES + 1);
    let shouter = desk.connected(secs(0));
    desk.receive(&mut session, shouter, &oversized, secs(0));
    let events = desk.poll(&mut session, GREETING_TIMEOUT);
    for visitor in [newcomer, stranger, idler, shouter] {
        assert!(
            events.contains(&DeskEvent::Done { visitor }),
            "{visitor:?} in {events:?}"
        );
    }
    assert!(desk.visitors.is_empty());
}

#[test]
fn the_desk_heartbeats_a_visitor_it_has_nothing_to_say_to() {
    let mut session = session();
    let mut desk = desk();
    let visitor = desk.connected(secs(0));
    desk.poll(&mut session, secs(0));
    desk.take_outgoing();
    desk.poll(&mut session, HEARTBEAT_INTERVAL);
    assert_eq!(
        desk.take_outgoing(),
        [(visitor, LobbyMessage::Heartbeat.encode())]
    );
}

#[test]
fn a_large_snapshot_gets_time_to_cross_a_slow_link() {
    let mut session = session();
    session.disconnected(A, secs(0));
    let mut call = Call::new(
        desk(),
        Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
        secs(0),
    );
    call.settle(&mut session, secs(0));
    let big = vec![7; 4 << 20];
    let tick = session.tick();
    call.desk
        .send_snapshot(&mut session, call.visitor, tick, 77, &big, secs(0));
    let crossing = snapshot::transfer_time(big.len() as u64);
    assert_eq!(crossing, secs(8));
    assert_eq!(call.desk.poll(&mut session, START_TIMEOUT), []);
    assert!(session.is_rejoining(A));
    assert_eq!(
        call.desk.poll(&mut session, START_TIMEOUT + crossing),
        [DeskEvent::Done {
            visitor: call.visitor
        }]
    );
}

#[test]
fn a_snapshot_no_client_would_accept_turns_the_rejoin_away() {
    let too_big = usize::try_from(snapshot::MAX_SNAPSHOT_BYTES).unwrap() + 1;
    for size in [0, too_big] {
        let mut session = session();
        session.disconnected(A, secs(0));
        let mut call = Call::new(
            desk(),
            Visit::rejoin(&dev(COMMIT), token(A), secs(0)),
            secs(0),
        );
        call.settle(&mut session, secs(0));
        let tick = session.tick();
        call.desk.send_snapshot(
            &mut session,
            call.visitor,
            tick,
            77,
            &vec![7; size],
            secs(0),
        );
        call.settle(&mut session, secs(0));
        assert_eq!(
            call.ended,
            Some(VisitEnd::Gone(GoneReason::TooLarge)),
            "{size}"
        );
        assert!(session.waiting() && !session.is_rejoining(A));
    }
}
