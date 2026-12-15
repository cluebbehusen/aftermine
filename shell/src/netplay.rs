//! LAN play: the lobby that gathers machines and starts a match, and the
//! link that carries a running match between them. The frame loop polls
//! both; sockets run on `aftermine_net::tcp` threads.

use crate::bot_label::{BotLabelStyle, bot_label};
use crate::game::Game;
use crate::game::checkpoint::{LanManifest, SaveCapture};
use crate::game::network::{CLIENT_BUFFER, NetRole};
use aftermine_net::discovery::Beacon;
use aftermine_net::{
    Advertiser, Build, ClientEnd, ClientSession, Closed, Connection, DEFAULT_PORT, Desk, DeskEvent,
    Exit, Gathering, GoneReason, Guest, GuestEnd, GuestEvent, HostEvent, HostSession, InstallId,
    Listener, LobbyEvent, MemberId, PlayerName, Release, RoomSeat, SeatHolder, SeatNotice,
    SeatState, StartContent, StartFailed, Token, Visit, VisitEnd, VisitEvent, VisitorId,
};
use aftermine_sim::scenario::{BotDifficulty, BotStance};
use aftermine_sim::{PlayerId, Scenario, Tick};
use anyhow::{Context, Result};
use macroquad::prelude::Vec2;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// After this long without a new tick, the waiting player is told why.
const WAIT_NOTICE: Duration = Duration::from_millis(500);

/// How long a host keeps finished connections open so every client hears
/// the last lines: a desync halt, or the batches that decided the match.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// How long a released seat's connection gets to write what is queued for
/// it: a client that lagged before it went away can have seconds of
/// batches ahead of its release, and a blocked write gives up on its own.
const FLUSH_GRACE: Duration =
    Duration::from_secs(aftermine_net::WRITE_TIMEOUT.as_secs() + CLOSE_GRACE.as_secs());

/// Connections awaiting Hello at once. Each holds two transport threads, so
/// later ones wait unaccepted until a slot frees.
const MAX_GREETING: usize = 8;

/// Why a running match ended for this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// The host is gone and the match was not decided.
    HostLost,
    /// The host dropped this machine's seat, which surrendered.
    Dropped,
    /// The host left before the match was decided.
    HostLeft,
    /// The host handed this machine's seat to a bot.
    Replaced,
    /// Rejoining found the seat gone from the match.
    SeatGone,
    /// Rejoining found the match over.
    Over,
    /// Rejoining found the match too large to send.
    TooLarge,
    /// A hash report disagreed and every machine halted.
    Desync {
        /// The report tick that disagreed.
        tick: Tick,
        /// Whether this machine's leave save keeps a replay: a client's
        /// always does, a host's only once its match is decided, since an
        /// undecided one stays a resumable LAN save.
        replay: bool,
    },
}

impl End {
    /// What to tell the player.
    pub(crate) fn notice(self) -> String {
        match self {
            End::HostLost => "Lost connection to the host.".to_owned(),
            End::Dropped => "The host dropped you from the match.".to_owned(),
            End::HostLeft => "The host left the match.".to_owned(),
            End::Replaced => "The host gave your place to a bot.".to_owned(),
            End::SeatGone => "You lost your seat while away.".to_owned(),
            End::Over => "That match is over.".to_owned(),
            End::TooLarge => "The match is too large to rejoin.".to_owned(),
            End::Desync {
                tick,
                replay: false,
            } => format!("Out of sync at {}.", crate::clock_label::ticks(tick)),
            End::Desync { tick, replay: true } => format!(
                "Out of sync at {}. Replay saved.",
                crate::clock_label::ticks(tick)
            ),
        }
    }
}

/// A running match's connections and session.
pub(crate) enum Link {
    /// This machine hosts.
    Host(HostLink),
    /// This machine joined a host.
    Client(ClientLink),
}

/// Who a running LAN match is waiting for or has lost track of, and
/// whether its host paused it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NetStatus {
    /// Seats the match waits for, with how long it has waited.
    pub(crate) waiting: Vec<(PlayerId, Duration)>,
    /// Seats the host has heard nothing from lately; play continues.
    pub(crate) quiet: Vec<PlayerId>,
    /// The host paused the match. Only a client is told.
    pub(crate) host_paused: bool,
}

impl NetStatus {
    fn hosted(session: &HostSession, now: Duration) -> Self {
        Self::from_notices(session.seats(now), Duration::ZERO, false)
    }

    /// The status a client hears, leaving out its own `seat`: a client that
    /// was away catches up on notices about itself before the host's latest.
    fn joined(session: &ClientSession, seat: PlayerId, now: Duration) -> Self {
        let (seats, heard) = session.seats();
        Self::from_notices(
            seats
                .iter()
                .filter(|notice| notice.seat != seat)
                .cloned()
                .collect(),
            now.saturating_sub(heard),
            session.host_paused(),
        )
    }

    fn from_notices(notices: Vec<SeatNotice>, since: Duration, host_paused: bool) -> Self {
        let mut status = Self {
            host_paused,
            ..Self::default()
        };
        for notice in notices {
            match notice.state {
                SeatState::Quiet => status.quiet.push(notice.seat),
                SeatState::Away { waited_ms } => status
                    .waiting
                    .push((notice.seat, Duration::from_millis(waited_ms) + since)),
            }
        }
        status
    }

    /// The pinned HUD line for this status, if it calls for one.
    fn notice(&self, game: &Game) -> Option<String> {
        if !self.quiet.is_empty() {
            Some(format!(
                "Lost connection to {}",
                seat_names(game, &self.quiet)
            ))
        } else if !self.waiting.is_empty() {
            let seats: Vec<PlayerId> = self.waiting.iter().map(|(seat, _)| *seat).collect();
            Some(format!("Waiting for {}", seat_names(game, &seats)))
        } else {
            self.host_paused.then(|| "Paused by the host".to_owned())
        }
    }
}

/// The seats' names as a sentence.
fn seat_names(game: &Game, seats: &[PlayerId]) -> String {
    let names: Vec<&str> = seats
        .iter()
        .map(|seat| game.scenario.players[usize::from(seat.0)].name.as_str())
        .collect();
    sentence(&names)
}

/// Names as a sentence: "Alex", "Alex and Sam", "Alex, Sam and Kim".
pub(crate) fn sentence(names: &[&str]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// Reports a listener's failures to accept. A listener that dies fails on
/// every poll, so each new kind of failure prints once.
#[derive(Debug, Default)]
struct AcceptErrors {
    last: Option<io::ErrorKind>,
}

impl AcceptErrors {
    /// The accepted connection, if any, printing a failure unlike the last
    /// one since a connection was accepted.
    fn take(&mut self, accepted: io::Result<Option<Connection>>) -> Option<Connection> {
        match accepted {
            Ok(connection) => {
                if connection.is_some() {
                    self.last = None;
                }
                connection
            }
            Err(error) => {
                if self.last != Some(error.kind()) {
                    eprintln!("cannot accept a LAN connection: {error}");
                }
                self.last = Some(error.kind());
                None
            }
        }
    }
}

/// A host's listener, which binds its address afresh after the app was
/// suspended. iOS and tvOS stop answering a suspended app's listening
/// socket, and its accepts keep reporting an empty queue rather than failing,
/// so only a new socket hears joiners and rejoins again.
struct HostListener {
    address: SocketAddr,
    /// `None` after a rebind failed; each accept tries binding again.
    listener: Option<Listener>,
    errors: AcceptErrors,
}

impl HostListener {
    fn new(listener: Listener) -> io::Result<Self> {
        Ok(Self {
            address: listener.local_addr()?,
            listener: Some(listener),
            errors: AcceptErrors::default(),
        })
    }

    /// The next waiting connection, if any. A listener lost to a failed
    /// rebind tries binding again first.
    fn accept(&mut self) -> Option<Connection> {
        if self.listener.is_none() {
            self.listener = Listener::bind(self.address).ok();
        }
        let accepted = self.listener.as_ref()?.try_accept();
        self.errors.take(accepted)
    }

    /// Closes the listening socket and binds its address again.
    fn relisten(&mut self) {
        self.listener = None;
        match Listener::bind(self.address) {
            Ok(listener) => self.listener = Some(listener),
            Err(error) => eprintln!("cannot listen again on {}: {error}", self.address),
        }
    }
}

/// The host's connections, one per client seat.
pub(crate) struct HostLink {
    session: HostSession,
    peers: Vec<(PlayerId, Connection)>,
    /// Takes the connections of players probing or rejoining their seats.
    listener: Option<HostListener>,
    desk: Desk,
    visitors: Vec<(VisitorId, Connection)>,
    /// Finished connections of seats that left, flushing their last lines.
    departing: Vec<(Connection, Duration)>,
    /// When the host finished every connection, once the match was decided
    /// and every client had acknowledged it, or on a desync.
    closing: Option<(Duration, Option<End>)>,
    clock: Pacing,
    /// Each joined seat's installation, for saves.
    installs: Vec<(PlayerId, InstallId)>,
    saves: Autosaves,
}

/// How often a host saves its running LAN match on its own: every minute
/// of play.
const LAN_AUTOSAVE_TICKS: Tick = 60 * aftermine_sim::TICKS_PER_SECOND as Tick;

/// When a host next saves its running LAN match on its own.
#[derive(Debug, Clone, Copy)]
struct Autosaves {
    /// The tick of the last one.
    last: Tick,
    /// Something worth saving at once happened: a wait began, or a seat was
    /// dropped or handed to a bot.
    due: bool,
    /// The match was waiting at the last pump.
    waiting: bool,
}

/// The client's connection to its host.
pub(crate) struct ClientLink {
    session: ClientSession,
    connection: Option<Connection>,
    closed: bool,
    clock: Pacing,
    /// Where the seat lives, to take it back from.
    home: Home,
    /// Taking the seat back after losing the connection.
    rejoin: Option<Rejoin>,
    /// The match as restored by a rejoin, for the app to install.
    rejoined: Option<Box<Game>>,
}

/// The host a client's seat lives on, and the token that proves it.
#[derive(Clone)]
struct Home {
    address: String,
    build: Build,
    token: Token,
    /// The host's name, for the player.
    host: String,
    /// The seat this client plays.
    seat: PlayerId,
}

impl Home {
    /// The seat on `ticket`, taken back as `build`, the running build, which
    /// the host checks as it would a fresh join.
    fn from_ticket(ticket: &crate::rejoin_ticket::Ticket, build: &Build) -> Self {
        Self {
            address: ticket.address.clone(),
            build: build.clone(),
            token: ticket.token,
            host: ticket.host.clone(),
            seat: PlayerId(ticket.seat),
        }
    }
}

/// How long a client keeps trying to take its seat back.
const REJOIN_WINDOW: Duration = Duration::from_secs(30);

/// The pause between rejoin attempts.
const REJOIN_PAUSE: Duration = Duration::from_secs(1);

/// How long one rejoin attempt waits to connect.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a join waits for each address of the host to answer: longer
/// than a rejoin attempt, since iOS can hold the first connect open behind
/// its Local Network prompt.
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);

/// A client taking its seat back.
struct Rejoin {
    home: Home,
    since: Duration,
    /// When the rejoin last ran, so time the app spent suspended is not
    /// counted against its window.
    polled: Duration,
    attempt: Attempt,
}

enum Attempt {
    Connecting(JoinHandle<io::Result<Connection>>),
    /// Connected; `game` is the restored match, once the snapshot arrived.
    Calling {
        connection: Connection,
        visit: Box<Visit>,
        game: Option<Box<Game>>,
    },
    /// Waiting to try again.
    Resting(Duration),
}

/// Where a rejoin stands.
enum RejoinPoll {
    Trying,
    /// The seat is back: the restored match and the connection to play it on.
    Back(Box<Game>, Connection),
    Failed(End),
}

impl Rejoin {
    fn start(home: Home, now: Duration) -> Self {
        let attempt = Attempt::Connecting(connect(&home.address));
        Self {
            home,
            since: now,
            polled: now,
            attempt,
        }
    }

    fn poll(&mut self, now: Duration) -> RejoinPoll {
        let gap = now.saturating_sub(self.polled);
        self.polled = now;
        if gap > aftermine_net::SUSPEND_GAP {
            self.since += gap;
        }
        let expired = now.saturating_sub(self.since) >= REJOIN_WINDOW;
        let retry = Attempt::Resting(now + REJOIN_PAUSE);
        match std::mem::replace(&mut self.attempt, Attempt::Resting(now)) {
            Attempt::Connecting(handle) if !handle.is_finished() => {
                self.attempt = Attempt::Connecting(handle);
            }
            Attempt::Connecting(handle) => {
                self.attempt = match handle.join() {
                    Ok(Ok(connection)) => Attempt::Calling {
                        connection,
                        visit: Box::new(Visit::rejoin(&self.home.build, self.home.token, now)),
                        game: None,
                    },
                    _ => retry,
                };
            }
            Attempt::Calling {
                connection,
                mut visit,
                mut game,
            } => match call(&connection, &mut visit, &mut game, now) {
                Ok(true) => {
                    if let Some(game) = game {
                        return RejoinPoll::Back(game, connection);
                    }
                    self.attempt = retry;
                }
                Ok(false) => {
                    self.attempt = Attempt::Calling {
                        connection,
                        visit,
                        game,
                    };
                }
                Err(Some(end)) => return RejoinPoll::Failed(end),
                Err(None) => self.attempt = retry,
            },
            Attempt::Resting(until) if now >= until => {
                self.attempt = Attempt::Connecting(connect(&self.home.address));
            }
            resting @ Attempt::Resting(_) => self.attempt = resting,
        }
        if expired {
            RejoinPoll::Failed(End::HostLost)
        } else {
            RejoinPoll::Trying
        }
    }
}

/// Moves one frame of a rejoin call: true once the seat is back, an end
/// when the host refused it for good, or `None` to try again.
fn call(
    connection: &Connection,
    visit: &mut Visit,
    game: &mut Option<Box<Game>>,
    now: Duration,
) -> Result<bool, Option<End>> {
    loop {
        let line = match connection.try_recv() {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(Closed) => return Err(None),
        };
        match visit.receive(&line, now) {
            Ok(Some(VisitEvent::Snapshot { seat, bytes, .. })) => {
                let restored = snapshot::decode(&bytes)
                    .and_then(|snapshot| Game::rejoined(snapshot, seat, crate::render::viewport()));
                let Ok(restored) = restored else {
                    return Err(None);
                };
                visit.ready(restored.state.hash());
                *game = Some(Box::new(restored));
            }
            Ok(Some(VisitEvent::Go)) => {
                for line in visit.take_outgoing() {
                    connection.send(&line);
                }
                return Ok(true);
            }
            Ok(Some(VisitEvent::Waiting) | None) => {}
            Err(VisitEnd::Gone(GoneReason::SeatTaken)) => return Err(Some(End::SeatGone)),
            Err(VisitEnd::Gone(GoneReason::Over | GoneReason::NoMatch)) => {
                return Err(Some(End::Over));
            }
            Err(VisitEnd::Gone(GoneReason::TooLarge)) => return Err(Some(End::TooLarge)),
            Err(VisitEnd::OtherBuild { .. }) => return Err(Some(End::HostLost)),
            Err(VisitEnd::Silent | VisitEnd::Protocol) => return Err(None),
        }
    }
    visit.poll(now).map_err(|_| None)?;
    for line in visit.take_outgoing() {
        connection.send(&line);
    }
    Ok(false)
}

/// Connects to `address` off the frame loop.
fn connect(address: &str) -> JoinHandle<io::Result<Connection>> {
    let address = address.to_owned();
    thread::spawn(move || Connection::connect_any(address.as_str(), CONNECT_TIMEOUT))
}

/// Frame timing and the last time the match advanced.
struct Pacing {
    last: Duration,
    tick: Tick,
    moved: Duration,
}

impl Pacing {
    fn new(now: Duration) -> Self {
        Self {
            last: now,
            tick: 0,
            moved: now,
        }
    }

    /// Seconds since the previous frame.
    fn step(&mut self, now: Duration) -> f32 {
        let dt = now.saturating_sub(self.last).as_secs_f32();
        self.last = now;
        dt
    }

    /// Whether the match has not advanced for a while with no network notice
    /// to explain it. Time spent under a notice does not count, so the match
    /// resuming afterwards is not mistaken for a stall.
    fn stalled(&mut self, game: &Game, now: Duration) -> bool {
        let tick = game.state.current_tick();
        if tick != self.tick || game.presentation.net_notice.is_some() {
            self.tick = tick;
            self.moved = now;
        }
        game.state.result().is_none()
            && !game.clock.paused
            && now.saturating_sub(self.moved) >= WAIT_NOTICE
    }
}

impl HostLink {
    /// The running match as a LAN save: every seat's unsealed orders, and
    /// who plays each joined seat.
    fn capture(&self, game: &Game) -> SaveCapture {
        let lan = LanManifest::new(&game.scenario, game.presentation.human, &self.installs);
        game.capture_save().for_lan(self.session.unsealed(), lan)
    }
}

impl Link {
    /// Binds a host's listener afresh, after the app was suspended.
    pub(crate) fn relisten(&mut self) {
        if let Self::Host(host) = self
            && let Some(listener) = &mut host.listener
        {
            listener.relisten();
        }
    }

    pub(crate) fn host(started: Started, game: &Game, now: Duration) -> Self {
        Self::Host(HostLink {
            session: started.session,
            peers: started.peers,
            listener: started.listener,
            desk: Desk::new(&started.build),
            visitors: Vec::new(),
            departing: Vec::new(),
            closing: None,
            clock: Pacing::new(now),
            installs: started.installs,
            saves: Autosaves {
                last: game.state.current_tick(),
                due: false,
                waiting: false,
            },
        })
    }

    fn client(session: ClientSession, connection: Connection, home: Home, now: Duration) -> Self {
        Self::Client(ClientLink {
            session,
            connection: Some(connection),
            closed: false,
            clock: Pacing::new(now),
            home,
            rejoin: None,
            rejoined: None,
        })
    }

    /// The ticket for the seat this client plays, so a relaunch can take it
    /// back; none for a host, or while the client is out of touch.
    pub(crate) fn ticket(&self, game: &Game) -> Option<crate::rejoin_ticket::Ticket> {
        let Link::Client(client) = self else {
            return None;
        };
        if client.rejoin.is_some() || client.connection.is_none() {
            return None;
        }
        Some(crate::rejoin_ticket::Ticket {
            address: client.home.address.clone(),
            host: client.home.host.clone(),
            map: game.scenario.name.clone(),
            seat: game.presentation.human.0,
            token: client.home.token,
            build: client.home.build.clone(),
            contact: 0,
        })
    }

    /// The match a rejoin restored since the last call, to install in place
    /// of the stale one.
    pub(crate) fn take_rejoined(&mut self) -> Option<Box<Game>> {
        match self {
            Link::Client(client) => client.rejoined.take(),
            Link::Host(_) => None,
        }
    }

    /// Who the match is waiting for or has lost track of.
    pub(crate) fn status(&self, now: Duration) -> NetStatus {
        match self {
            Link::Host(host) => NetStatus::hosted(&host.session, now),
            Link::Client(client) => NetStatus::joined(&client.session, client.home.seat, now),
        }
    }

    /// Whether this machine hosts the match.
    pub(crate) fn hosting(&self) -> bool {
        matches!(self, Link::Host(_))
    }

    /// Drops a seat the match is waiting for: it surrenders and play
    /// resumes. Only the host can.
    pub(crate) fn drop_seat(&mut self, seat: PlayerId) {
        if let Link::Host(host) = self {
            host.session.drop_seat(seat);
            host.saves.due = true;
        }
    }

    /// The host's save of the running match; none on a client.
    pub(crate) fn capture_lan_save(&self, game: &Game) -> Option<SaveCapture> {
        let Link::Host(host) = self else {
            return None;
        };
        Some(host.capture(game))
    }

    /// Remembers the installations of seats no client holds, such as the
    /// players out of a resumed match, so the next save still lists them.
    pub(crate) fn remember_installs(&mut self, saved: &[(PlayerId, InstallId)]) {
        if let Link::Host(host) = self {
            for &(seat, install) in saved {
                if !host.installs.iter().any(|&(held, _)| held == seat) {
                    host.installs.push((seat, install));
                }
            }
        }
    }

    /// Makes the host's own save due again, after one failed.
    pub(crate) fn rearm_autosave(&mut self) {
        if let Link::Host(host) = self {
            host.saves.due = true;
        }
    }

    /// The host's own save of the running match when one is due: every
    /// minute of play, when a wait begins, and when a seat is dropped or
    /// handed to a bot. None on a client or once the match is decided.
    pub(crate) fn lan_autosave(&mut self, game: &Game) -> Option<SaveCapture> {
        let Link::Host(host) = self else {
            return None;
        };
        let tick = game.state.current_tick();
        let timed = tick >= host.saves.last + LAN_AUTOSAVE_TICKS;
        if game.state.result().is_some() || !(timed || host.saves.due) {
            return None;
        }
        host.saves.last = tick;
        host.saves.due = false;
        Some(host.capture(game))
    }

    /// Hands a seat the match is waiting for to a bot, and play resumes.
    /// Only the host can. The bot and the session change together, so no
    /// order from the seat's player seals beside the bot's.
    pub(crate) fn replace_seat(
        &mut self,
        game: &mut Game,
        seat: PlayerId,
        difficulty: BotDifficulty,
        stance: BotStance,
    ) -> Result<()> {
        if let Link::Host(host) = self {
            let config = game.take_over_seat(seat, difficulty, stance)?;
            host.session.replace_seat(seat, config);
            host.saves.due = true;
            let name = &game.scenario.players[usize::from(seat.0)].name;
            game.presentation
                .toast(format!("A bot took over {name}'s seat"));
        }
        Ok(())
    }

    /// Moves lines, runs due ticks, and reports how the match ended, once.
    pub(crate) fn pump(&mut self, game: &mut Game, now: Duration) -> Option<End> {
        match self {
            Link::Host(host) => host.pump(game, now),
            Link::Client(client) => client.pump(game, now),
        }
    }

    /// Leaves the match, handing back finished connections to flush their
    /// last lines. A host of a decided match lets a client still behind
    /// receive the deciding batches; an undecided host tells its clients it
    /// left. A client tells its host it left, surrendering its seat.
    pub(crate) fn leave(self, game: &Game, now: Duration) -> Option<Lingering> {
        let peers = match self {
            Link::Host(mut host) => {
                if game.state.result().is_none() {
                    host.session.abandon();
                    host.send_outgoing();
                }
                host.peers
                    .into_iter()
                    .map(|(_, connection)| connection)
                    .chain(host.departing.into_iter().map(|(connection, _)| connection))
                    .chain(host.visitors.into_iter().map(|(_, connection)| connection))
                    .collect()
            }
            Link::Client(mut client) => {
                let connection = client.connection.take()?;
                client.session.leave();
                for line in client.session.take_outgoing() {
                    connection.send(&line);
                }
                vec![connection]
            }
        };
        Some(Lingering {
            peers: peers
                .into_iter()
                .map(|mut connection| {
                    connection.finish();
                    connection
                })
                .collect(),
            since: now,
        })
    }
}

/// A departed machine's finished connections, flushing their last lines.
pub(crate) struct Lingering {
    peers: Vec<Connection>,
    since: Duration,
}

impl Lingering {
    /// Drains the connections; false once every one closed or the grace ran
    /// out.
    pub(crate) fn pump(&mut self, now: Duration) -> bool {
        self.peers.retain(|connection| drain(connection).is_ok());
        !self.peers.is_empty() && now.saturating_sub(self.since) < CLOSE_GRACE
    }
}

impl HostLink {
    fn pump(&mut self, game: &mut Game, now: Duration) -> Option<End> {
        let dt = self.clock.step(now);
        if let Some((since, end)) = self.closing {
            // A client that lost its connection near the end still asks
            // after its seat: it hears the match is over.
            self.serve_visitors(game, now);
            self.peers
                .retain(|(_, connection)| drain(connection).is_ok());
            let done = self.peers.is_empty() || now.saturating_sub(since) >= CLOSE_GRACE;
            if done && end.is_some() {
                self.peers.clear();
                self.closing = Some((since, None));
                return end;
            }
            return None;
        }

        let mut closed = Vec::new();
        for (seat, connection) in &self.peers {
            loop {
                match connection.try_recv() {
                    Ok(Some(line)) => self.session.receive(*seat, &line, now),
                    Ok(None) => break,
                    Err(Closed) => {
                        self.session.disconnected(*seat, now);
                        closed.push(*seat);
                        break;
                    }
                }
            }
        }
        self.peers.retain(|(seat, _)| !closed.contains(seat));
        self.serve_visitors(game, now);
        for order in game.take_outbox() {
            self.session.submit(order);
        }

        game.host_frame(&mut self.session, dt, now);
        if game.state.result().is_some() {
            // Every seat stops acting once the match is decided; the clients
            // still owe their final hashes, so none retires now.
            self.session.conclude();
        } else {
            for seat in self.session.playing_seats() {
                if !game.state.accepts_commands(seat) {
                    self.session.retire_seat(seat);
                }
            }
        }

        let mut end = None;
        let mut released = Vec::new();
        for event in self.session.poll(now) {
            match event {
                HostEvent::Released { seat, exit } => {
                    released.push(seat);
                    if exit == Exit::Left {
                        let name = &game.scenario.players[usize::from(seat.0)].name;
                        game.presentation.toast(format!("{name} left the match"));
                    }
                }
                HostEvent::Lost { seat } => self.peers.retain(|(peer, _)| *peer != seat),
                HostEvent::Desync { tick, .. } => {
                    end = Some(End::Desync {
                        tick,
                        replay: game.state.result().is_some(),
                    });
                }
            }
        }
        game.presentation.net_notice = NetStatus::hosted(&self.session, now).notice(game);
        let waiting = self.session.waiting();
        self.saves.due |= waiting && !self.saves.waiting;
        self.saves.waiting = waiting;
        self.send_outgoing();
        for seat in released {
            if let Some(index) = self.peers.iter().position(|(peer, _)| *peer == seat) {
                let (_, mut connection) = self.peers.remove(index);
                connection.finish();
                self.departing.push((connection, now));
            }
        }
        self.departing.retain(|(connection, since)| {
            drain(connection).is_ok() && now.saturating_sub(*since) < FLUSH_GRACE
        });
        // A decided match still waits for the final acknowledgements, so
        // a divergence in the last report ticks is caught, not dropped.
        let settled = game.state.result().is_some() && self.session.caught_up();
        if end.is_some() || settled {
            for (_, connection) in &mut self.peers {
                connection.finish();
            }
            self.closing = Some((now, end));
        } else if self.clock.stalled(game, now) && game.presentation.net_notice.is_none() {
            game.presentation.net_notice = Some("Waiting for players...".to_owned());
        }
        None
    }

    /// Takes new visitors, reads them, snapshots the match for a rejoin,
    /// and hands an admitted visitor's connection to the session. The desk's
    /// lines go out first, so Go precedes anything the session says.
    fn serve_visitors(&mut self, game: &Game, now: Duration) {
        if let Some(listener) = &mut self.listener {
            while self.visitors.len() < MAX_GREETING {
                let Some(connection) = listener.accept() else {
                    break;
                };
                let visitor = self.desk.connected(now);
                self.visitors.push((visitor, connection));
            }
        }
        let mut closed = Vec::new();
        for (visitor, connection) in &self.visitors {
            loop {
                match connection.try_recv() {
                    Ok(Some(line)) => self.desk.receive(&mut self.session, *visitor, &line, now),
                    Ok(None) => break,
                    Err(Closed) => {
                        self.desk.disconnected(&mut self.session, *visitor);
                        closed.push(*visitor);
                        break;
                    }
                }
            }
        }
        self.visitors
            .retain(|(visitor, _)| !closed.contains(visitor));
        let mut admitted = Vec::new();
        let mut done = Vec::new();
        for event in self.desk.poll(&mut self.session, now) {
            match event {
                // The session waits, so the world sits at its tick.
                DeskEvent::Snapshot { visitor, .. } => {
                    let snapshot = game
                        .world_snapshot()
                        .and_then(|snapshot| snapshot::encode(&snapshot));
                    match snapshot {
                        Ok(bytes) if game.state.current_tick() == self.session.tick() => {
                            let tick = self.session.tick();
                            self.desk.send_snapshot(
                                &mut self.session,
                                visitor,
                                tick,
                                game.state.hash(),
                                &bytes,
                                now,
                            );
                        }
                        Ok(_) => {}
                        // A world that cannot travel cannot be rejoined:
                        // turn the visitor away for good rather than let it
                        // retry.
                        Err(error) => {
                            eprintln!("cannot send a rejoin snapshot: {error:#}");
                            self.desk
                                .refuse(&mut self.session, visitor, GoneReason::TooLarge);
                            done.push(visitor);
                        }
                    }
                }
                DeskEvent::Admitted { visitor, seat } => admitted.push((visitor, seat)),
                DeskEvent::Done { visitor } => done.push(visitor),
            }
        }
        for (visitor, line) in self.desk.take_outgoing() {
            if let Some((_, connection)) = self.visitors.iter().find(|(id, _)| *id == visitor) {
                connection.send(&line);
            }
        }
        for (visitor, seat) in admitted {
            if let Some(index) = self.visitors.iter().position(|(id, _)| *id == visitor) {
                let (_, connection) = self.visitors.remove(index);
                self.peers.retain(|(peer, _)| *peer != seat);
                self.peers.push((seat, connection));
            }
        }
        for visitor in done {
            if let Some(index) = self.visitors.iter().position(|(id, _)| *id == visitor) {
                let (_, mut connection) = self.visitors.remove(index);
                connection.finish();
                self.departing.push((connection, now));
            }
        }
    }

    fn send_outgoing(&mut self) {
        for (seat, line) in self.session.take_outgoing() {
            if let Some((_, connection)) = self.peers.iter().find(|(peer, _)| *peer == seat) {
                connection.send(&line);
            }
        }
    }
}

impl ClientLink {
    fn pump(&mut self, game: &mut Game, now: Duration) -> Option<End> {
        let dt = self.clock.step(now);
        if let Some(rejoin) = &mut self.rejoin {
            match rejoin.poll(now) {
                RejoinPoll::Trying => {
                    game.presentation.net_notice = Some("Reconnecting to the host...".to_owned());
                    return None;
                }
                RejoinPoll::Back(mut restored, connection) => {
                    // Orders given while reconnecting still stand: the match
                    // waited for this seat.
                    for order in game.take_outbox() {
                        restored.issue(order);
                    }
                    let tick = restored.state.current_tick();
                    self.session = ClientSession::at(tick, now);
                    self.connection = Some(connection);
                    self.closed = false;
                    self.rejoin = None;
                    self.rejoined = Some(restored);
                    return None;
                }
                RejoinPoll::Failed(end) => {
                    self.rejoin = None;
                    return Some(end);
                }
            }
        }
        let connection = self.connection.as_ref()?;
        if !self.closed {
            loop {
                match connection.try_recv() {
                    Ok(Some(line)) => {
                        if let Err(end) = self.session.receive(&line, now) {
                            return self.lost(end, game, now);
                        }
                    }
                    Ok(None) => break,
                    Err(Closed) => {
                        self.closed = true;
                        break;
                    }
                }
            }
        }
        // A host naming a seat the match does not have broke the protocol.
        let roster = game.scenario.players.len();
        let replaced = self.session.take_replaced();
        let named = self.session.seats().0.iter().map(|notice| notice.seat);
        if named
            .chain(replaced.iter().map(|&(seat, _)| seat))
            .any(|seat| usize::from(seat.0) >= roster)
        {
            return Some(self.end(ClientEnd::Protocol));
        }
        for (seat, config) in replaced {
            game.mirror_bot(seat, config);
            let name = &game.scenario.players[usize::from(seat.0)].name;
            game.presentation
                .toast(format!("A bot took over {name}'s seat"));
        }
        for order in game.take_outbox() {
            self.session.send(order);
        }

        // A closed connection or the host's last word leaves nothing to
        // buffer against: run every batch that arrived.
        let keep = if self.closed || self.session.parting() {
            0
        } else {
            CLIENT_BUFFER
        };
        game.client_frame(&mut self.session, dt, keep);

        if self.closed {
            if self.session.backlog() > 0 {
                return None;
            }
            // The host said why it closed: that is the end, not a loss.
            if self.session.parting()
                && let Err(end) = self.session.poll(now)
            {
                return Some(self.end(end));
            }
            return self.lost(ClientEnd::HostSilent, game, now);
        }
        if let Err(end) = self.session.poll(now) {
            return self.lost(end, game, now);
        }
        for line in self.session.take_outgoing() {
            connection.send(&line);
        }
        game.presentation.net_notice =
            NetStatus::joined(&self.session, self.home.seat, now).notice(game);
        if self.clock.stalled(game, now) && game.presentation.net_notice.is_none() {
            game.presentation.net_notice = Some("Waiting for the host...".to_owned());
        }
        None
    }

    /// The session ended. A host gone from an undecided match is rejoined
    /// rather than given up on; a decided one ends quietly.
    fn lost(&mut self, end: ClientEnd, game: &Game, now: Duration) -> Option<End> {
        let gone = matches!(end, ClientEnd::HostSilent | ClientEnd::Protocol);
        if gone && game.state.result().is_some() {
            self.connection = None;
            return None;
        }
        if gone {
            self.connection = None;
            self.rejoin = Some(Rejoin::start(self.home.clone(), now));
            return None;
        }
        Some(self.end(end))
    }

    fn end(&mut self, end: ClientEnd) -> End {
        self.connection = None;
        match end {
            ClientEnd::Desync { tick } => End::Desync { tick, replay: true },
            ClientEnd::HostSilent | ClientEnd::Protocol => End::HostLost,
            ClientEnd::Released(Release::Dropped) => End::Dropped,
            ClientEnd::Released(Release::Replaced) => End::Replaced,
            ClientEnd::HostLeft => End::HostLeft,
        }
    }
}

/// Reads and discards whatever arrived, reporting whether the connection
/// is still open.
fn drain(connection: &Connection) -> Result<(), Closed> {
    while connection.try_recv()?.is_some() {}
    Ok(())
}

/// Gathering machines until a match starts.
pub(crate) enum Lobby {
    /// This machine joins a host.
    Client(ClientLobby),
    /// This machine takes back a seat in a running match.
    Rejoin(Box<Returning>),
}

/// A client taking back its seat after the app was closed, from its ticket.
pub(crate) struct Returning {
    home: Home,
    rejoin: Rejoin,
    /// Why it gave up, once it did.
    failed: Option<String>,
}

impl Returning {
    /// Starts taking back the seat on `ticket` as `build`, the running build.
    pub(crate) fn new(ticket: &crate::rejoin_ticket::Ticket, build: &Build, now: Duration) -> Self {
        let home = Home::from_ticket(ticket, build);
        Self {
            rejoin: Rejoin::start(home.clone(), now),
            home,
            failed: None,
        }
    }

    fn poll(&mut self, now: Duration) -> Option<(Game, Link)> {
        if self.failed.is_some() {
            return None;
        }
        match self.rejoin.poll(now) {
            RejoinPoll::Trying => None,
            RejoinPoll::Back(game, connection) => {
                let session = ClientSession::at(game.state.current_tick(), now);
                Some((
                    *game,
                    Link::client(session, connection, self.home.clone(), now),
                ))
            }
            RejoinPoll::Failed(end) => {
                self.failed = Some(end.notice());
                None
            }
        }
    }

    fn status(&self) -> String {
        self.failed
            .clone()
            .unwrap_or_else(|| format!("Rejoining {}'s match...", self.home.host))
    }
}

impl Lobby {
    /// Polls the lobby; returns the match once it starts.
    pub(crate) fn poll(&mut self, now: Duration, viewport: Vec2) -> Option<(Game, Link)> {
        match self {
            Lobby::Client(client) => client.poll(now, viewport),
            Lobby::Rejoin(returning) => returning.poll(now),
        }
    }

    /// One line describing where the lobby stands.
    pub(crate) fn status(&self) -> String {
        match self {
            Lobby::Client(client) => client.status(),
            Lobby::Rejoin(returning) => returning.status(),
        }
    }

    /// One line per seat, once the lobby knows who sits where.
    pub(crate) fn roster(&self) -> Vec<String> {
        match self {
            Lobby::Client(client) => client.roster(),
            Lobby::Rejoin(_) => Vec::new(),
        }
    }

    /// A joiner's view of the host's setup: the map, who sits where, and
    /// its own seat; `None` until both arrive, and for a host.
    pub(crate) fn room_view(&self) -> Option<(&Scenario, &[RoomSeat], PlayerId)> {
        let Lobby::Client(ClientLobby {
            state: Joining::Gathering { guest, .. },
            ..
        }) = self
        else {
            return None;
        };
        let (seats, seat) = guest.room()?;
        Some((guest.map()?, seats, seat))
    }

    /// A client's name and the address it joins, so leaving can reopen the
    /// Join form filled in; `None` for a rejoin.
    pub(crate) fn joining(&self) -> Option<(&PlayerName, &str)> {
        match self {
            Lobby::Client(ClientLobby { address, name, .. }) => Some((name, address)),
            Lobby::Rejoin(_) => None,
        }
    }

    /// A client that gave up: the name it joined as, the address it tried,
    /// and why it failed.
    pub(crate) fn failure(&self) -> Option<(&PlayerName, &str, &str)> {
        match self {
            Lobby::Client(ClientLobby {
                address,
                name,
                state: Joining::Failed(reason),
                ..
            }) => Some((name, address, reason)),
            _ => None,
        }
    }
}

/// Whether a host address can contain `ch`: host names, IPv4 and bracketed
/// IPv6 addresses, and a port.
/// Whether a lobby listening on `bound` advertises. Beacons are IPv4
/// broadcasts and joiners dial the address one came from, so only an IPv4
/// listener other machines can reach announces itself.
fn advertises(bound: std::net::SocketAddr) -> bool {
    bound.is_ipv4() && !bound.ip().is_loopback()
}

pub(crate) fn address_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':' | '[' | ']')
}

/// A typed host address with its port, the default when it names none, or
/// why it cannot reach a host.
pub(crate) fn parse_join_address(typed: &str) -> Result<String, &'static str> {
    const NOT_AN_ADDRESS: &str = "that isn't an address - try one like 192.168.1.20";
    const BAD_PORT: &str = "the port must be a number from 1 to 65535";
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("enter the host's address");
    }
    if let Ok(socket) = typed.parse::<SocketAddr>() {
        return if socket.port() == 0 {
            Err(BAD_PORT)
        } else {
            Ok(typed.to_owned())
        };
    }
    match typed.parse::<IpAddr>() {
        Ok(IpAddr::V4(_)) => return Ok(format!("{typed}:{DEFAULT_PORT}")),
        Ok(IpAddr::V6(_)) => return Ok(format!("[{typed}]:{DEFAULT_PORT}")),
        Err(_) => {}
    }
    if let Some(inner) = typed.strip_prefix('[') {
        // A bracketed address with a valid port already parsed above.
        return match inner.strip_suffix(']').map(str::parse::<Ipv6Addr>) {
            Some(Ok(_)) => Ok(format!("{typed}:{DEFAULT_PORT}")),
            _ => Err(NOT_AN_ADDRESS),
        };
    }
    let (host, port) = match typed.rsplit_once(':') {
        Some((host, _)) if host.contains(':') => return Err(NOT_AN_ADDRESS),
        Some((host, port)) => match port.parse::<u16>() {
            Ok(port) if port != 0 => (host, port),
            _ => return Err(BAD_PORT),
        },
        None => (typed, DEFAULT_PORT),
    };
    if host_name(host) {
        Ok(format!("{host}:{port}"))
    } else {
        Err(NOT_AN_ADDRESS)
    }
}

/// Whether `host` is a well-formed DNS name. An all-digit last label is
/// refused, which catches unfinished or out-of-range IPv4 addresses such as
/// `192.168.1` and `192.168.1.300`.
fn host_name(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    let label = |label: &str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    };
    host.len() <= 253
        && host.split('.').all(label)
        && host
            .rsplit('.')
            .next()
            .is_some_and(|last| !last.chars().all(|ch| ch.is_ascii_digit()))
}

/// Where other machines reach a listener bound to `bound`. A wildcard bind
/// shows the addresses of the interfaces this machine routes through to the
/// internet and to Tailscale's service address, which differ only when a
/// tailnet is up.
fn reachable(bound: SocketAddr) -> String {
    if !bound.ip().is_unspecified() {
        return bound.to_string();
    }
    let mut shown: Vec<String> = Vec::new();
    for probe in [
        Ipv4Addr::new(192, 0, 2, 1),
        Ipv4Addr::new(100, 100, 100, 100),
    ] {
        if let Some(ip) = routed_from(probe) {
            let address = SocketAddr::new(ip, bound.port()).to_string();
            if !shown.contains(&address) {
                shown.push(address);
            }
        }
    }
    if shown.is_empty() {
        format!("port {}", bound.port())
    } else {
        shown.join(" or ")
    }
}

/// The local address this machine would send to `probe` from. Connecting a
/// UDP socket only picks a route; it sends nothing.
fn routed_from(probe: Ipv4Addr) -> Option<IpAddr> {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| {
            socket.connect((probe, 9))?;
            socket.local_addr()
        })
        .ok()
        .map(|local| local.ip())
        .filter(|ip| !ip.is_unspecified())
}

/// A host's lobby sockets: accepting connections, running the `aftermine-net`
/// lobby over them, and handing the seated ones to the match. Seating is
/// the caller's policy: it answers [`HostLobby::poll`]'s events and
/// publishes the room.
pub(crate) struct HostLobby {
    /// Moves on to the match once it starts.
    listener: Option<HostListener>,
    address: String,
    build: Build,
    /// The TCP port joiners connect to.
    port: u16,
    /// Announces the lobby on the local network; `None` on loopback, which
    /// nobody else can reach, or where the platform refuses the socket.
    advertiser: Option<Advertiser>,
    gathering: Gathering,
    connections: Vec<(MemberId, Connection)>,
    /// Members refused, removed, or dropped since the last flush, whose
    /// connections finish once their last line is out.
    farewells: Vec<MemberId>,
    /// Finished connections flushing their last line.
    leaving: Vec<(Connection, Duration)>,
}

/// A started match's session and connections, for its link.
pub(crate) struct Started {
    session: HostSession,
    peers: Vec<(PlayerId, Connection)>,
    listener: Option<HostListener>,
    build: Build,
    installs: Vec<(PlayerId, InstallId)>,
}

/// Where a running start stands.
pub(crate) enum StartPoll {
    /// Waiting for every seated member to be ready.
    Waiting,
    /// Every machine is at tick zero: the session, each seated member's
    /// connection, and the listener the match keeps for rejoins.
    Started(Box<Started>),
    /// The start failed; the members who caused it leave through the next
    /// poll, and the rest are back in the room.
    Failed(StartFailed),
}

impl HostLobby {
    /// Binds the lobby's listener and its beacon socket afresh, after the
    /// app was suspended.
    pub(crate) fn relisten(&mut self) {
        if let Some(listener) = &mut self.listener {
            listener.relisten();
        }
        if self.advertiser.is_some() {
            self.advertiser = Advertiser::new().ok();
        }
    }

    /// Listens on `address` for builds that pair with `build` to play `map`.
    pub(crate) fn open(address: &str, build: &Build, map: &Scenario) -> Result<Self> {
        let listener =
            Listener::bind(address).with_context(|| format!("cannot listen on {address}"))?;
        let bound = listener
            .local_addr()
            .with_context(|| format!("cannot listen on {address}"))?;
        let advertiser = advertises(bound).then(Advertiser::new).and_then(Result::ok);
        let listener =
            HostListener::new(listener).with_context(|| format!("cannot listen on {address}"))?;
        Ok(Self {
            listener: Some(listener),
            address: reachable(bound),
            build: build.clone(),
            port: bound.port(),
            advertiser,
            gathering: Gathering::new(build, map),
            connections: Vec::new(),
            farewells: Vec::new(),
            leaving: Vec::new(),
        })
    }

    /// Where other machines reach this lobby.
    pub(crate) fn address(&self) -> &str {
        &self.address
    }

    /// A joined member's name.
    pub(crate) fn name(&self, member: MemberId) -> Option<&PlayerName> {
        self.gathering.name(member)
    }

    /// A joined member's installation.
    pub(crate) fn install(&self, member: MemberId) -> Option<InstallId> {
        self.gathering.install(member)
    }

    /// Announces the lobby on the local network, at most once per beacon
    /// interval: `host`'s lobby on `map`, `players` of `seats` here.
    pub(crate) fn advertise(
        &mut self,
        host: &PlayerName,
        map: &str,
        players: usize,
        seats: usize,
        now: Duration,
    ) {
        if let Some(advertiser) = &mut self.advertiser {
            let beacon = Beacon::new(&self.build, host.clone(), self.port, map, players, seats);
            advertiser.poll(&beacon, now);
        }
    }

    /// Accepts and reads connections and reports who joined and who left;
    /// a leaver's connection is already closed. No one is accepted while a
    /// start runs.
    pub(crate) fn poll(&mut self, now: Duration, starting: bool) -> Vec<LobbyEvent> {
        self.leaving.retain(|(connection, since)| {
            drain(connection).is_ok() && now.saturating_sub(*since) < CLOSE_GRACE
        });
        if !starting {
            self.accept(now);
        }
        for (member, connection) in &self.connections {
            loop {
                match connection.try_recv() {
                    Ok(Some(line)) => self.gathering.receive(*member, &line, now),
                    Ok(None) => break,
                    Err(Closed) => {
                        self.gathering.disconnected(*member);
                        break;
                    }
                }
            }
        }
        let mut events = self.gathering.poll(now);
        for event in &events {
            match event {
                // A member dropped in the poll that accepted it still gets
                // the host's queued Hello, which tells another build why it
                // cannot join; dropping the connection would abort that line.
                LobbyEvent::Left { member } | LobbyEvent::Turned { member } => {
                    self.farewells.push(*member);
                }
                LobbyEvent::Joined { .. } => {}
            }
        }
        events.retain(|event| !matches!(event, LobbyEvent::Turned { .. }));
        self.flush(now);
        events
    }

    /// Accepts waiting connections while fewer than [`MAX_GREETING`] have
    /// yet to introduce themselves.
    fn accept(&mut self, now: Duration) {
        let mut unnamed = self
            .connections
            .iter()
            .filter(|(member, _)| self.gathering.name(*member).is_none())
            .count();
        while unnamed < MAX_GREETING {
            let Some(connection) = self.listener.as_mut().and_then(HostListener::accept) else {
                break;
            };
            let member = self.gathering.connected(now);
            self.connections.push((member, connection));
            unnamed += 1;
        }
    }

    /// Turns a joined member away: every seat holds a person.
    pub(crate) fn refuse(&mut self, member: MemberId) {
        self.gathering.refuse(member);
        self.farewells.push(member);
    }

    /// Removes a member at the host's request.
    pub(crate) fn remove(&mut self, member: MemberId) {
        self.gathering.remove(member);
        self.farewells.push(member);
    }

    /// Shows the room, then sends everything queued.
    pub(crate) fn publish(
        &mut self,
        room: &[RoomSeat],
        seat_of: impl Fn(MemberId) -> Option<PlayerId>,
        now: Duration,
    ) {
        self.gathering.publish(room, seat_of);
        self.flush(now);
    }

    /// Sends what the lobby queued, then finishes refused and removed
    /// connections.
    fn flush(&mut self, now: Duration) {
        for (member, line) in self.gathering.take_outgoing() {
            if let Some((_, connection)) = self.connections.iter().find(|(id, _)| *id == member) {
                connection.send(&line);
            }
        }
        for member in std::mem::take(&mut self.farewells) {
            if let Some(index) = self.connections.iter().position(|(id, _)| *id == member) {
                let (_, mut connection) = self.connections.remove(index);
                connection.finish();
                self.leaving.push((connection, now));
            }
        }
    }

    /// Starts `scenario` with the host on `host` and each member of
    /// `seated` on its seat; `host_hash` is the host's tick-zero hash.
    pub(crate) fn start(
        &mut self,
        content: StartContent<'_>,
        host: PlayerId,
        seated: &[(MemberId, PlayerId)],
        host_hash: u64,
        now: Duration,
    ) {
        self.gathering
            .start(content, host, seated, host_hash, now, crate::entropy::token);
        self.flush(now);
    }

    /// Abandons a running start; everyone returns to the room.
    pub(crate) fn cancel_start(&mut self) {
        self.gathering.cancel_start();
    }

    /// Advances a running start; on success the seated connections leave
    /// with the session.
    pub(crate) fn poll_start(
        &mut self,
        now: Duration,
        seated: &[(MemberId, PlayerId)],
    ) -> StartPoll {
        let started = self.gathering.poll_start(now);
        self.flush(now);
        match started {
            Ok(None) => StartPoll::Waiting,
            Ok(Some(session)) => {
                let mut peers = Vec::new();
                let mut installs = Vec::new();
                for &(member, seat) in seated {
                    if let Some(index) = self.connections.iter().position(|(id, _)| *id == member) {
                        peers.push((seat, self.connections.remove(index).1));
                    }
                    if let Some(install) = self.gathering.install(member) {
                        installs.push((seat, install));
                    }
                }
                StartPoll::Started(Box::new(Started {
                    session,
                    peers,
                    listener: self.listener.take(),
                    build: self.build.clone(),
                    installs,
                }))
            }
            Err(failed) => StartPoll::Failed(failed),
        }
    }
}

/// The host's notice for a failed start.
pub(crate) fn start_failed_notice(failed: StartFailed) -> &'static str {
    match failed {
        StartFailed::TimedOut => "A player didn't get ready",
        StartFailed::Mismatch { .. } => "A player is out of sync",
        StartFailed::Protocol { .. } => "A player left",
    }
}

/// The host's name as a room shows it: the player's, or else the seat's.
pub(crate) fn shown_host_name(
    host_name: Option<&PlayerName>,
    scenario: &Scenario,
    seat: PlayerId,
) -> PlayerName {
    host_name.cloned().unwrap_or_else(|| {
        PlayerName::new(&scenario.players[usize::from(seat.0)].name)
            .unwrap_or_else(|_| PlayerName::new("Host").expect("a valid name"))
    })
}

/// One line per seat: its number, who plays it, and whether that is the
/// host or the player at `you`.
pub(crate) fn roster_lines(seats: &[RoomSeat], you: Option<PlayerId>) -> Vec<String> {
    seats
        .iter()
        .enumerate()
        .map(|(seat, room)| {
            let mark = if you.is_some_and(|you| usize::from(you.0) == seat) {
                " (you)"
            } else {
                ""
            };
            let who = match &room.holder {
                SeatHolder::Host { name } => format!("{name} (host)"),
                SeatHolder::Player { name } => format!("{name}{mark}"),
                SeatHolder::Bot { difficulty, stance } => {
                    bot_label(*difficulty, *stance, BotLabelStyle::Controller)
                }
                SeatHolder::Open => "Open".to_owned(),
                SeatHolder::Reserved { name } => format!("Was {name}"),
            };
            format!("{}. {who}", seat + 1)
        })
        .collect()
}

/// Why a connect to `address` failed. Apple platforms report a connect
/// that Local Network privacy blocked as an unreachable host, so there the
/// reason points at the setting.
fn unreachable(address: &str, error: &io::Error, apple: bool) -> String {
    let unreachable = matches!(
        error.kind(),
        io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable
    );
    if apple && unreachable {
        format!(
            "Cannot reach {address}: check that you share the host's network and that \
             Aftermine is allowed under Privacy & Security > Local Network"
        )
    } else {
        eprintln!("Cannot reach {address}: {error}");
        format!("Cannot reach {address}")
    }
}

/// A client joining a host.
pub(crate) struct ClientLobby {
    address: String,
    build: Build,
    name: PlayerName,
    install: InstallId,
    state: Joining,
}

enum Joining {
    Connecting(JoinHandle<io::Result<Connection>>),
    /// In the host's lobby; `game` is a start being readied.
    Gathering {
        connection: Connection,
        guest: Box<Guest>,
        game: Option<(Box<Game>, PlayerId)>,
    },
    Failed(String),
    Started,
}

impl ClientLobby {
    /// Starts connecting to the host at `address`, to join as `name`.
    pub(crate) fn new(address: &str, build: &Build, name: PlayerName, install: InstallId) -> Self {
        Self::within(JOIN_TIMEOUT, address, build, name, install)
    }

    /// Starts connecting to the host at `address`, giving each address it
    /// names `bound` to answer.
    fn within(
        bound: Duration,
        address: &str,
        build: &Build,
        name: PlayerName,
        install: InstallId,
    ) -> Self {
        let target = address.to_owned();
        let connect = move || Connection::connect_any(target.as_str(), bound);
        Self {
            address: address.to_owned(),
            build: build.clone(),
            name,
            install,
            state: Joining::Connecting(thread::spawn(connect)),
        }
    }

    fn status(&self) -> String {
        match &self.state {
            Joining::Connecting(_) => format!("Connecting to {}...", self.address),
            Joining::Gathering { game: Some(_), .. } => "Starting...".to_string(),
            Joining::Gathering { guest, .. } => match guest.room() {
                Some((seats, _)) => {
                    let host = seats.iter().find_map(|seat| match &seat.holder {
                        SeatHolder::Host { name } => Some(name.as_str()),
                        _ => None,
                    });
                    format!(
                        "Waiting for {} to start the match",
                        host.unwrap_or("the host")
                    )
                }
                None => format!("Joining {}...", self.address),
            },
            Joining::Failed(reason) => reason.clone(),
            Joining::Started => "Started".to_owned(),
        }
    }

    /// One line per seat once the room arrived, marking this player.
    fn roster(&self) -> Vec<String> {
        match &self.state {
            Joining::Gathering { guest, .. } => guest
                .room()
                .map(|(seats, you)| roster_lines(seats, Some(you)))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn poll(&mut self, now: Duration, viewport: Vec2) -> Option<(Game, Link)> {
        let state = std::mem::replace(&mut self.state, Joining::Started);
        let (next, started) = self.advance(state, now, viewport);
        self.state = next;
        started
    }

    fn advance(
        &self,
        state: Joining,
        now: Duration,
        viewport: Vec2,
    ) -> (Joining, Option<(Game, Link)>) {
        let failed = |reason: String| (Joining::Failed(reason), None);
        match state {
            Joining::Connecting(handle) if handle.is_finished() => match handle.join() {
                Ok(Ok(connection)) => {
                    let mut guest = Box::new(Guest::new(
                        &self.build,
                        self.name.clone(),
                        self.install,
                        now,
                    ));
                    for line in guest.take_outgoing() {
                        connection.send(&line);
                    }
                    (
                        Joining::Gathering {
                            connection,
                            guest,
                            game: None,
                        },
                        None,
                    )
                }
                Ok(Err(error)) => failed(unreachable(
                    &self.address,
                    &error,
                    cfg!(any(target_os = "macos", target_os = "ios")),
                )),
                Err(_) => failed("Connecting failed".to_owned()),
            },
            Joining::Gathering {
                connection,
                mut guest,
                mut game,
            } => {
                loop {
                    let line = match connection.try_recv() {
                        Ok(Some(line)) => line,
                        Ok(None) => break,
                        Err(Closed) => {
                            return failed(if game.is_some() {
                                "The start failed; try joining again".to_owned()
                            } else {
                                "The host closed the lobby".to_owned()
                            });
                        }
                    };
                    match guest.receive(&line, now) {
                        Ok(Some(GuestEvent::Start { seat, scenario })) => {
                            match Game::networked(*scenario, seat, NetRole::Client, viewport) {
                                Ok(built) => {
                                    guest.ready(built.state.hash());
                                    game = Some((Box::new(built), seat));
                                }
                                Err(error) => {
                                    eprintln!("Cannot start: {error}");
                                    return failed("Cannot start this match".to_owned());
                                }
                            }
                        }
                        Ok(Some(GuestEvent::Resume { seat, tick, bytes })) => {
                            let restored = snapshot::decode(&bytes)
                                .and_then(|world| Game::rejoined(world, seat, viewport))
                                .and_then(|built| {
                                    anyhow::ensure!(
                                        built.state.current_tick() == tick,
                                        "the saved match is at a different point"
                                    );
                                    Ok(built)
                                });
                            match restored {
                                Ok(built) => {
                                    guest.ready(built.state.hash());
                                    game = Some((Box::new(built), seat));
                                }
                                Err(error) => {
                                    eprintln!("Cannot resume: {error}");
                                    return failed("Cannot resume this match".to_owned());
                                }
                            }
                        }
                        // A room during a start means the start is off.
                        Ok(Some(GuestEvent::Room)) => game = None,
                        // Stop reading at Go: the batches behind it belong to
                        // the link.
                        Ok(Some(GuestEvent::Go { token })) => {
                            for line in guest.take_outgoing() {
                                connection.send(&line);
                            }
                            let Some((built, seat)) = game else {
                                return failed("Connection error".to_owned());
                            };
                            let host = guest.room().and_then(|(seats, _)| {
                                seats.iter().find_map(|seat| match &seat.holder {
                                    SeatHolder::Host { name } => Some(name.to_string()),
                                    _ => None,
                                })
                            });
                            let home = Home {
                                address: self.address.clone(),
                                build: self.build.clone(),
                                token,
                                host: host.unwrap_or_else(|| "the host".to_owned()),
                                seat,
                            };
                            let session = ClientSession::at(built.state.current_tick(), now);
                            let link = Link::client(session, connection, home, now);
                            return (Joining::Started, Some((*built, link)));
                        }
                        Ok(Some(GuestEvent::Map) | None) => {}
                        Err(end) => return failed(self.ended(end)),
                    }
                }
                if let Err(end) = guest.poll(now) {
                    return failed(self.ended(end));
                }
                for line in guest.take_outgoing() {
                    connection.send(&line);
                }
                (
                    Joining::Gathering {
                        connection,
                        guest,
                        game,
                    },
                    None,
                )
            }
            other => (other, None),
        }
    }

    /// Why the lobby ended, for the player.
    fn ended(&self, end: GuestEnd) -> String {
        match end {
            GuestEnd::OtherBuild { commit } => {
                eprintln!(
                    "The host runs build {commit}; this is build {}",
                    self.build.commit
                );
                "The host is on a different version".to_owned()
            }
            GuestEnd::Full => "The match is full".to_owned(),
            GuestEnd::Removed => "The host removed you from the lobby".to_owned(),
            GuestEnd::Underway => "That match already started".to_owned(),
            GuestEnd::Silent => "Lost connection to the host".to_owned(),
            GuestEnd::Protocol => "Connection error".to_owned(),
        }
    }
}

pub(crate) mod snapshot;

#[cfg(test)]
mod tests;
