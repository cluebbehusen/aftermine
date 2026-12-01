#![doc = include_str!("../README.md")]

use aftermine_driver::build_identity;
use aftermine_driver::client::Client;
use aftermine_driver::device::Family;
use aftermine_driver::smoke;
use aftermine_kit::render;
use aftermine_kit::runner;
use aftermine_protocol::{Reply, StateFilter, hash_hex};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, builder::TypedValueParser};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "aftermine-driver",
    version,
    about = "Headless harness and live-game client for Aftermine"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Record the bundled matches that play behind Home. Run from the
    /// repository root after a change that stops their checkpoints loading.
    HomeReplays {
        /// Where the recordings go.
        #[arg(long, default_value = "assets/home")]
        out: PathBuf,
    },
    /// Run a scenario headless at full speed.
    Run {
        /// Scenario path, or "skirmish" for the built-in map.
        scenario: String,
        /// Ticks to simulate.
        #[arg(long, default_value_t = 2000)]
        ticks: u64,
        /// Let scenario-configured bots play.
        #[arg(long)]
        bots: bool,
        /// Hand every seat to the Standard, Balanced bot, so a shipped
        /// scenario whose first seat is normally human plays to completion.
        #[arg(long, conflicts_with = "bots")]
        all_bots: bool,
        /// Record and save a replay here.
        #[arg(long)]
        save_replay: Option<PathBuf>,
        /// Also print the ASCII map at the end.
        #[arg(long)]
        map: bool,
    },
    /// Evaluate player-facing bots and emit one compact JSONL row per exact
    /// seed/profile leg, stopping at the match result.
    BotEval {
        /// Scenario paths, or "skirmish" for the built-in map.
        #[arg(required = true)]
        scenarios: Vec<String>,
        /// Maximum simultaneous matches; bounded by available CPUs. Use 1 for serial legs.
        #[arg(long, default_value = "4")]
        jobs: std::num::NonZeroUsize,
        /// Maximum ticks per match.
        #[arg(long, default_value_t = 60_000, value_parser = clap::value_parser!(u64).range(1..))]
        ticks: u64,
        /// Stalls of one reason on one unit that stop a leg as a `stall_loop`
        /// anomaly instead of running it to the ceiling; 0 disables the stop.
        #[arg(long, default_value_t = aftermine_driver::bot_eval::DEFAULT_STALL_LOOP_LIMIT)]
        stall_loop_limit: u64,
        /// Consecutive seed cells per scenario for player-facing profile
        /// comparisons.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..))]
        runs: u64,
        /// First personality seed. Seats and subsequent runs receive
        /// deterministic seeds; use `--same-personality-seed` to consume one
        /// shared seed per two-seat run.
        #[arg(long)]
        personality_seed_base: Option<u64>,
        /// Player-facing skill rung.
        #[arg(long, default_value_t = aftermine_sim::scenario::BotDifficulty::Standard)]
        difficulty: aftermine_sim::scenario::BotDifficulty,
        /// Player-facing strategic posture.
        #[arg(long, default_value_t = aftermine_sim::scenario::BotStance::Balanced)]
        stance: aftermine_sim::scenario::BotStance,
        /// Difficulty for seat one. Supplying this requires a two-seat
        /// scenario; omit it to use `--difficulty` for both seats.
        #[arg(long)]
        opponent_difficulty: Option<aftermine_sim::scenario::BotDifficulty>,
        /// Strategic posture for seat one. Supplying this requires a two-seat
        /// scenario; omit it to use `--stance` for both seats.
        #[arg(long)]
        opponent_stance: Option<aftermine_sim::scenario::BotStance>,
        /// Give both seats the same personality seed. This isolates difficulty
        /// when both stances match and requires a two-seat scenario.
        #[arg(long)]
        same_personality_seed: bool,
        /// On a two-seat scenario, run a second leg with the two complete
        /// controller configurations exchanged between seats.
        #[arg(long)]
        paired: bool,
        /// Stable candidate or build identifier. Required when evidence is
        /// persisted with `--out`, `--replay-dir`, or
        /// `--decision-trace-out`.
        #[arg(long)]
        candidate: Option<String>,
        /// Atomically publish JSONL here instead of standard output. An
        /// existing file is never replaced.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Preserve one replay per leg in this directory without replacing
        /// any existing evidence.
        #[arg(long, requires = "out")]
        replay_dir: Option<PathBuf>,
        /// Atomically publish opt-in player-facing decision traces as JSONL.
        /// Requires the compact evaluation index to be persisted too.
        #[arg(
            long,
            requires = "out",
            value_parser = clap::builder::PathBufValueParser::new().map(Box::new)
        )]
        decision_trace_out: Option<Box<PathBuf>>,
    },
    /// Pool the seats of evaluation rows, from `bot-eval` or `bot-ladder`, by
    /// team layout and difficulty: failure incidents, deliveries, reactivity,
    /// income and the impact ledger.
    BotSummary {
        /// rows.jsonl files.
        #[arg(required = true)]
        rows: Vec<PathBuf>,
        /// Print the summary as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Run a ladder manifest: aftermine-opponent against itself at pairs of
    /// difficulty rungs, both seats sharing a personality seed and each pair
    /// with the rungs swapped, then publish its rows and print each
    /// comparison against its gate.
    BotLadder {
        /// Ladder manifest; its map paths resolve against its directory.
        manifest: PathBuf,
        /// Directory for rows.jsonl; existing rows are never replaced.
        #[arg(long)]
        out: PathBuf,
        /// Maximum simultaneous matches; bounded by available CPUs.
        #[arg(long, default_value = "4")]
        jobs: std::num::NonZeroUsize,
        /// Candidate recorded in the rows. Defaults to the build's version
        /// and revision.
        #[arg(long)]
        candidate: Option<String>,
        /// Directory for a replay of every leg, with their compact rows in
        /// legs.jsonl.
        #[arg(long)]
        replay_dir: Option<PathBuf>,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The impact ledger over recorded games: what every unit and building
    /// did, valued in scrap. Value dealt is damage done, credited to
    /// whoever hit; enabled is damage friendly shooters dealt to targets
    /// only that kind could see; income and payback cover the economy, and
    /// spending is split by phase. Seats pool by controller.
    /// Accepts replays and match recordings, not player saves.
    ReplayLedger {
        /// Replay or match recording paths.
        #[arg(required = true)]
        replays: Vec<PathBuf>,
        /// Print each game's ledgers as JSON instead of the pooled report.
        #[arg(long)]
        json: bool,
    },
    /// Report rows written by `bot-ladder`.
    BotLadderReport {
        /// rows.jsonl files.
        #[arg(required = true)]
        rows: Vec<PathBuf>,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Compare two `bot-ladder` runs of the same legs game by game: games
    /// that played identically, every game whose winner changed, the paired
    /// change in the higher rung's share of net worth, and each rung's
    /// failure incidents, reactivity and fights on both sides.
    BotLadderDiff {
        /// The base run's rows.jsonl.
        base: PathBuf,
        /// The branch run's rows.jsonl.
        branch: PathBuf,
        /// Print the comparison as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Play scripted challengers against the bot: one challenger seat and
    /// one bot seat per game on two-seat maps, the challenger in seat 0 on
    /// even seeds and seat 1 on odd ones, the bot's personality seed the
    /// game's seed plus 9000. Prints each family's record per rung with a
    /// 95% Wilson interval on its share of decided games.
    BotGauntlet {
        /// Families, comma-separated: forward-fabricator, scuttler-raid,
        /// lancer-harass, held-army, buzzard-harass, bombard-siege,
        /// ranged-hold, ball-rush, kestrel-push, novice, or "tuning",
        /// "held-out" or "yardstick". The bot's fights in each family's
        /// games follow its record.
        #[arg(long, value_delimiter = ',', required = true)]
        families: Vec<String>,
        /// Two-seat maps, comma-separated.
        #[arg(long, value_delimiter = ',', required = true)]
        maps: Vec<String>,
        /// The bot's rungs.
        #[arg(long, value_delimiter = ',', default_value = "prime")]
        difficulties: Vec<aftermine_sim::scenario::BotDifficulty>,
        /// The bot's stances.
        #[arg(long, value_delimiter = ',', default_value = "balanced")]
        stances: Vec<aftermine_sim::scenario::BotStance>,
        /// Game seeds as `from..to`, the last excluded.
        #[arg(long, default_value = "0..10", value_parser = parse_seed_range)]
        seeds: std::ops::Range<u64>,
        /// The tick an undecided game stops at.
        #[arg(long, default_value_t = 24_000)]
        tick_limit: u64,
        /// Games to play at once.
        #[arg(long, default_value_t = std::num::NonZeroUsize::new(8).expect("nonzero"))]
        jobs: std::num::NonZeroUsize,
        /// Write every game's row here as JSON lines.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Save every game's replay in this directory.
        #[arg(long)]
        replay_dir: Option<PathBuf>,
        /// Print the records as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Game-state tests: restore each case's recorded game at its fork,
    /// let this build's bot play on from a cold start against a scripted
    /// continuation of the player, and check what the bot kept.
    BotFork {
        /// The case manifest (JSON: {"cases": [...]}).
        #[arg(long)]
        cases: PathBuf,
        /// Continuation seeds, as from..to.
        #[arg(long, default_value = "0..5", value_parser = parse_seed_range)]
        seeds: std::ops::Range<u64>,
        /// Games to play at once.
        #[arg(long, default_value_t = std::num::NonZeroUsize::new(8).expect("nonzero"))]
        jobs: std::num::NonZeroUsize,
        /// Start the bot cold at the fork instead of letting it watch the
        /// game up to there.
        #[arg(long)]
        cold: bool,
        /// Write every game's row here as JSON lines.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Run the staged pressure scenarios: a scripted attacker presses one
    /// situation on a bot seat, and each run reports whether the bot answered
    /// by its deadline. Every scenario runs at each difficulty and
    /// personality seed, as authored and reflected left to right, and the
    /// report gives each scenario's passes over its runs.
    BotPressure {
        /// Directory of pressure scenarios.
        #[arg(long, default_value = "driver/evaluation/pressure")]
        dir: PathBuf,
        /// The defender's rungs.
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "scrapheap,salvage,standard,veteran,prime"
        )]
        difficulties: Vec<aftermine_sim::scenario::BotDifficulty>,
        /// The defender's personality seeds as `from..to`, the last excluded.
        #[arg(long, default_value = "0..3", value_parser = parse_seed_range)]
        seeds: std::ops::Range<u64>,
        /// Run each scenario only as authored, not also reflected.
        #[arg(long)]
        no_mirror: bool,
        /// Runs to play at once.
        #[arg(long, default_value = "4")]
        jobs: std::num::NonZeroUsize,
        /// Print every run's outcome as JSON.
        #[arg(long)]
        json: bool,
        /// Save each run's replay here, named
        /// `{scenario}-{difficulty}-seed{n}[-mirrored].json`.
        #[arg(long)]
        replay_dir: Option<PathBuf>,
    },
    /// Stage armies on open ground and report what each destroyed of the
    /// other's value per value it lost: every pair of kinds at even prices,
    /// then mixed armies such as artillery behind a front line. Each fight
    /// plays from both seats and sums both.
    FightLab {
        /// Kinds the matrix covers; every combat kind but the cradle
        /// machines when omitted.
        #[arg(long, value_delimiter = ',', value_parser = parse_unit_kind)]
        kinds: Option<Vec<aftermine_sim::stats::UnitKind>>,
        /// Scrap a side spends on each matrix fight.
        #[arg(long, value_delimiter = ',', default_value = "1400,2800")]
        budgets: Vec<u32>,
        /// Skip the mixed-army fights.
        #[arg(long)]
        no_mixed: bool,
        /// Fights to play at once.
        #[arg(long, default_value = "4")]
        jobs: std::num::NonZeroUsize,
        /// Print the lab as JSON.
        #[arg(long)]
        json: bool,
        /// Measure the bot's counter chart and write it in place of the
        /// checked-in one, from the repository root.
        #[arg(long, conflicts_with = "check")]
        write: bool,
        /// Measure the bot's counter chart and fail unless the checked-in
        /// one matches it.
        #[arg(long)]
        check: bool,
    },
    /// Time bot decisions on a fixed workload: average and p99 wall time per
    /// decision and total CPU, per seat and pooled, beside the fog-honest
    /// observation build. Seats decide
    /// serially in seat order with tracing off, so total CPU is the sum of
    /// decision wall times on one thread. Ticks without a due decision are
    /// excluded. Timing never changes commands: the reported command and
    /// final hashes equal an untimed run.
    BotCost {
        /// Named workload: `duel` (Skirmish, both seats, 6,000 ticks),
        /// `skyhook` (Skyhook Anchorage's seven bot seats, 20,000 ticks),
        /// `mature-armies` (mirrored staged armies on Basalt Spine, 3,000
        /// ticks) or `maw` (those armies with a mirrored Maw each). Every bot
        /// seat plays Standard, Balanced, personality seed 0.
        #[arg(required_unless_present = "scenario", conflicts_with = "scenario")]
        workload: Option<aftermine_driver::bot_cost::Workload>,
        /// Custom scenario path, or "skirmish", in place of a named workload.
        /// Its authored bot seats and profiles play.
        #[arg(long, requires = "ticks")]
        scenario: Option<String>,
        /// Ticks from the scenario start; defaults to the workload's window.
        /// A match result ends the run early.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        ticks: Option<u64>,
        /// Emit JSON instead of the table.
        #[arg(long)]
        json: bool,
        /// Also save the timed run as a replay, for `tick-scan` and
        /// `tick-profile`.
        #[arg(long)]
        save_replay: Option<PathBuf>,
    },
    /// Time every tick of a replay and rank its costliest windows, to
    /// choose where `tick-profile` should look. Recorded commands replay;
    /// controllers do not run.
    TickScan {
        /// Scenario-origin or checkpoint-origin replay.
        replay: String,
        /// Ticks per ranked window.
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u64).range(1..))]
        window: u64,
        /// Windows to list.
        #[arg(long, default_value_t = 10)]
        top: usize,
        /// Replay this many times and keep each tick's fastest time. One
        /// pass on a loaded machine counts every preemption as simulation,
        /// so its slowest ticks are no evidence of a spike.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        passes: u32,
        /// Emit JSON instead of the table.
        #[arg(long)]
        json: bool,
    },
    /// Profile the simulation inside a window of recorded ticks: rebuild the
    /// replay to `--from`, re-simulate the window from that world again and
    /// again under macOS's `sample`, and report each function's share of the
    /// samples inside `State::tick`. Repetitions are identical, so a single
    /// tick still gathers thousands of samples. Controllers do not run; the
    /// recorded commands replay.
    TickProfile {
        /// Scenario-origin or checkpoint-origin replay.
        replay: String,
        /// First tick of the window: the world before commands stamped with
        /// it run.
        #[arg(long)]
        from: u64,
        /// Ticks in the window.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..))]
        ticks: u64,
        /// Seconds to sample; about a thousand samples each.
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(1..=600))]
        seconds: u64,
        /// Rows per table.
        #[arg(long, default_value_t = 20)]
        top: usize,
        /// Also break down the outermost function whose name contains this.
        #[arg(long)]
        focus: Option<String>,
        /// Emit JSON instead of the tables.
        #[arg(long)]
        json: bool,
    },
    /// Re-execute a replay and report (or check) the final hash.
    Replay {
        /// Replay JSON path.
        path: PathBuf,
        /// Override the tick count from the replay metadata.
        #[arg(long)]
        ticks: Option<u64>,
        /// Stop at this tick, a prefix of the recording: later commands stay
        /// unplayed and the run still succeeds. `--ticks` instead sets the
        /// full length and fails if commands remain after it.
        #[arg(long)]
        until: Option<u64>,
        /// Fail unless the final hash equals this (0x-prefixed hex).
        #[arg(long)]
        expect_hash: Option<String>,
        /// Every N ticks, also print one JSON line with the state hash and a
        /// running digest of every tick report so far (events and motion,
        /// which the state hash never sees), so two builds can be compared
        /// before the end. States are sampled only every N ticks while
        /// reports accumulate every tick, so N above 1 can miss a state
        /// difference that comes and goes between samples; use 1 to prove
        /// two builds identical.
        #[arg(long)]
        hash_every: Option<std::num::NonZeroU64>,
        /// Run past the built-in replay length bound.
        #[arg(long)]
        allow_long: bool,
    },
    /// Re-run a recorded match's bots and print one seat's decision
    /// traces as JSON lines: what it knew, wanted, bought and ran, and what
    /// each attack it launched needed and sent. Refused at the first tick
    /// this build's bot would have played differently.
    ReplayTrace {
        /// Replay path, JSON or `.amreplay`.
        path: PathBuf,
        /// The bot seat to trace.
        #[arg(long)]
        seat: u8,
        /// First decision tick to print.
        #[arg(long, default_value_t = 0)]
        from: u64,
        /// Last decision tick to print; the re-run stops after it.
        #[arg(long, default_value_t = u64::MAX)]
        to: u64,
    },
    /// Inspect a replay as stable JSON: metadata, command activity, outcome,
    /// and exact snapshots at selected simulation ticks.
    ReplayInspect {
        /// Replay path, JSON or `.amreplay`. A player save is refused.
        path: PathBuf,
        /// State ticks to capture, repeatable or comma-separated. Tick N is
        /// before commands stamped N execute. Defaults to the final tick.
        #[arg(long = "tick", value_delimiter = ',')]
        ticks: Vec<u64>,
        /// Also capture the fog-honest view belonging to this seat.
        #[arg(long)]
        fog_seat: Option<u8>,
        /// Include the omniscient ASCII map in every state snapshot.
        #[arg(long)]
        map: bool,
    },
    /// Digest a replay for review without screenshots: an event timeline
    /// (battles, expansions, tech firsts, eliminations, lulls), per-seat
    /// digests at intervals, and a coarse ASCII minimap. Large games read
    /// tighter with `--every 10000` or `--minimaps none`.
    ReplaySummary {
        /// Replay path, JSON or `.amreplay`. A player save is refused.
        path: PathBuf,
        /// Stop after this state tick (tick N is before commands stamped N
        /// execute); clamped to the replay's recorded duration.
        #[arg(long)]
        until: Option<u64>,
        /// Digest cadence in ticks. Defaults to duration/16, clamped to
        /// [2000, 10000].
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        every: Option<u64>,
        /// Emit JSON instead of the text digest.
        #[arg(long)]
        json: bool,
        /// Minimaps on digests: every digest, sparse (every fourth and the
        /// final), or none.
        #[arg(long, default_value = "sparse", value_parser = ["all", "sparse", "none"])]
        minimaps: String,
    },
    /// Render a scenario state to a PNG (software rasterizer, no window).
    Render {
        /// Scenario path, or "skirmish".
        scenario: String,
        /// Ticks to simulate first.
        #[arg(long, default_value_t = 0)]
        ticks: u64,
        /// Let scenario-configured bots play during those ticks.
        #[arg(long)]
        bots: bool,
        /// Hand every seat to the Standard, Balanced bot before rendering.
        #[arg(long, conflicts_with = "bots")]
        all_bots: bool,
        /// Output PNG path.
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Timed mass-battle bench: ticks per second and tick latency at scale.
    /// It prints the final state hash for comparing runs but checks nothing.
    Bench {
        /// Units per side.
        #[arg(long, default_value_t = 250)]
        units: u32,
        /// Ticks to run.
        #[arg(long, default_value_t = 2_000)]
        ticks: u32,
    },
    /// Measure a map: room per seat, route lengths by domain, resources,
    /// artillery pressure, spawn spacing.
    MapAudit {
        /// Scenario path, or "skirmish".
        scenario: String,
        /// Emit JSON instead of the table.
        #[arg(long)]
        json: bool,
    },
    /// Recompute match statistics from a replay: scrap and army-value
    /// series, and losses.
    ReplayStats {
        /// Replay JSON path.
        path: PathBuf,
        /// Sample stride in ticks.
        #[arg(long, default_value_t = 200)]
        every: u64,
    },
    /// Talk to a running shell (`aftermine-shell --debug-server`).
    Live {
        /// Shell debug-server address.
        #[arg(long, default_value = "127.0.0.1:4123")]
        addr: String,
        #[command(subcommand)]
        cmd: LiveCmd,
    },
    /// Resume a record prefix and profile a live Playing interval in a
    /// temporary real GPU-backed shell.
    ProfileShell {
        /// Scenario-origin replay JSON whose prefix becomes the live match.
        replay: PathBuf,
        /// First tick included in the measured window.
        #[arg(long, default_value_t = 0)]
        from: u64,
        /// Tick at which the harness pauses and reports.
        #[arg(long)]
        to: u64,
        /// Live wall-clock speed multiplier.
        #[arg(long, default_value_t = 8.0)]
        speed: f64,
        /// Debug-server port for the temporary shell.
        #[arg(long, default_value_t = 4198)]
        port: u16,
        /// Profile the development shell instead of release.
        #[arg(long)]
        dev: bool,
    },
    /// Run named native frame workloads and report where each frame's time
    /// goes: Home, then small and large matches, fogged and open, held at
    /// zooms from near to far and across camera motions, then a 500-unit mass
    /// battle with and without seat zero's army selected, and a late Skyhook
    /// Anchorage view of its densest flyers. Stays on one fixed frame
    /// sequence so runs compare.
    ProfileGraphics {
        /// Keep only workloads whose name contains this.
        #[arg(long)]
        only: Option<String>,
        /// Repeats per workload; tables report the median.
        #[arg(long, default_value_t = 1)]
        trials: usize,
        /// Write the full report here as JSON.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Show each mean's change from a report written by --out.
        #[arg(long)]
        compare: Option<PathBuf>,
        /// Wait for the GPU after each frame and time the wait. Changes frame
        /// pacing, so compare only against other --gpu runs.
        #[arg(long)]
        gpu: bool,
        /// Leave a pass undrawn; repeatable. Against a --gpu run without it,
        /// the change in GPU wait is what the pass costs the GPU.
        #[arg(long)]
        skip: Vec<String>,
        /// Leave clock speeds to the OS. By default two spinning threads hold
        /// them up, because a quiet Mac runs a light frame several times slower
        /// and less repeatably.
        #[arg(long)]
        natural_clocks: bool,
        /// Debug-server port for the temporary shells.
        #[arg(long, default_value_t = 4199)]
        port: u16,
        /// Profile the development shell instead of release.
        #[arg(long)]
        dev: bool,
    },
    /// Serve the debug protocol windowless: a persistent headless match
    /// (no GPU, no wall clock — always driven mode) that every
    /// `driver live` verb can drive. Screenshots are CPU schematic
    /// renders of the whole map.
    Session {
        /// TCP port to listen on (the shell's default, so `driver live`
        /// needs no --addr when only one server runs).
        #[arg(long, default_value_t = aftermine_protocol::DEFAULT_PORT)]
        port: u16,
        /// Starting scenario path, or "skirmish" for the built-in map.
        #[arg(long, default_value = "skirmish")]
        scenario: String,
        /// Seconds a silent connection may sit before it is closed.
        #[arg(long, default_value_t = 30 * 60, value_parser = clap::value_parser!(u64).range(1..))]
        idle_timeout: u64,
        /// Make this a playtest for these seats, comma-separated: every
        /// other seat gets the bot below. With one seat the client plays it
        /// on --port; with several, seat i's client connects to --port + i,
        /// sees and commands only that seat, and the clock moves once every
        /// seat has asked it to, by the shortest step.
        #[arg(long, requires = "replay_out", value_delimiter = ',')]
        player: Vec<u8>,
        /// The playtest bots' skill rung.
        #[arg(long, requires = "player", default_value_t = aftermine_sim::scenario::BotDifficulty::Standard)]
        difficulty: aftermine_sim::scenario::BotDifficulty,
        /// The playtest bots' posture.
        #[arg(long, requires = "player", default_value_t = aftermine_sim::scenario::BotStance::Balanced)]
        stance: aftermine_sim::scenario::BotStance,
        /// Seat `n`'s bot takes personality seed this plus `n`.
        #[arg(long, requires = "player", default_value_t = 0)]
        personality_seed: u64,
        /// The tick a playtest stops at.
        #[arg(long, requires = "player")]
        tick_limit: Option<u64>,
        /// Where a playtest rewrites its replay after every advance.
        #[arg(long, requires = "player")]
        replay_out: Option<PathBuf>,
        /// With --player: the fewest ticks one advance may run, short of
        /// the tick limit, to hold the player to a pace.
        #[arg(long, requires = "player")]
        min_step: Option<u64>,
        /// With --player: the most orders the player may send in any
        /// minute of game time.
        #[arg(long, requires = "player")]
        orders_per_minute: Option<std::num::NonZeroU32>,
    },
    /// Print every Roster page as plain text: the rules a player reads in
    /// game, for an agent that plays through `driver live`.
    Rules,
    /// Automated end-to-end check against a live shell.
    Smoke {
        /// Shell debug-server address.
        #[arg(long, default_value = "127.0.0.1:4123")]
        addr: String,
        /// Build and spawn an isolated shell first, then kill it after.
        #[arg(long)]
        spawn: bool,
    },
    /// Perceptual-diff screenshot suite: canonical screens from a spawned
    /// automation shell, compared against gitignored per-machine references.
    /// A local gate, never CI.
    Shots {
        /// Debug-server port for the spawned shell.
        #[arg(long, default_value_t = 4151)]
        port: u16,
        /// Adopt the current captures as the new references.
        #[arg(long)]
        bless: bool,
        /// Reference/run directory.
        #[arg(long, default_value = "shots")]
        dir: PathBuf,
        /// Mean per-channel difference tolerated, in percent. The default
        /// sits above run-to-run font antialiasing jitter and below a small
        /// UI element appearing or vanishing.
        #[arg(long, default_value_t = 0.01)]
        threshold: f64,
    },
    /// Build the iPad app, install it, and launch it on a paired iPad or
    /// an iPad simulator (`cargo ipad`). Asks which device when there are
    /// several, remembering the last choice.
    Ipad {
        /// Device name, name fragment, or identifier; skips the picker.
        #[arg(long)]
        device: Option<String>,
        /// Print the available devices and stop.
        #[arg(long)]
        list: bool,
    },
    /// Build the Apple TV app, install it, and launch it on a paired Apple
    /// TV or an Apple TV simulator (`cargo tv`). Asks which device when
    /// there are several, remembering the last choice.
    Tv {
        /// Device name, name fragment, or identifier; skips the picker.
        #[arg(long)]
        device: Option<String>,
        /// Print the available devices and stop.
        #[arg(long)]
        list: bool,
    },
    /// Build the signed Mac app and open it (`cargo mac`). Unlike a
    /// workspace run, it keeps saves in iCloud Drive.
    Mac,
}

mod live_cli;
mod parse;

use live_cli::{LiveCmd, capture_sequence, live_requests};

/// Per-tick latency digest for bench output: mean, median, p99, and the
/// worst tick with its index.
fn latency_summary(samples_ns: &[u64]) -> String {
    if samples_ns.is_empty() {
        return "no samples".to_string();
    }
    let mut sorted = samples_ns.to_vec();
    sorted.sort_unstable();
    let ms = |ns: u64| ns as f64 / 1_000_000.0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a quantile in [0, 1] of a sample count is a valid index"
    )]
    let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize];
    let mean = samples_ns.iter().sum::<u64>() / samples_ns.len() as u64;
    let (worst_tick, worst) = samples_ns
        .iter()
        .enumerate()
        .max_by_key(|(index, ns)| (**ns, std::cmp::Reverse(*index)))
        .expect("nonempty samples");
    format!(
        "mean {:.3}ms p50 {:.3} p99 {:.3} max {:.2} @tick {}",
        ms(mean),
        ms(at(0.5)),
        ms(at(0.99)),
        ms(*worst),
        worst_tick,
    )
}

/// The build's version and revision, marked dirty when the tree was.
fn default_candidate() -> String {
    let build = build_identity();
    let revision: String = build.revision.chars().take(12).collect();
    let dirty = if build.dirty == "false" { "" } else { "-dirty" };
    format!("{}-{revision}{dirty}", build.version)
}

/// A seed range written `from..to`, the last excluded.
/// A unit kind by its lowercase name, such as `lancer`.
fn parse_unit_kind(text: &str) -> Result<aftermine_sim::stats::UnitKind, String> {
    serde_json::from_value(serde_json::Value::String(text.trim().to_owned()))
        .map_err(|_| format!("{text:?} is not a unit kind"))
}

fn parse_seed_range(text: &str) -> Result<std::ops::Range<u64>, String> {
    let (from, to) = text
        .split_once("..")
        .ok_or_else(|| format!("{text:?} is not a range like 0..10"))?;
    let parse = |part: &str| {
        part.trim()
            .parse::<u64>()
            .map_err(|error| format!("{part:?} in {text:?}: {error}"))
    };
    let (from, to) = (parse(from)?, parse(to)?);
    if from >= to {
        return Err(format!("{text:?} holds no seed"));
    }
    Ok(from..to)
}

/// Prints `value` as pretty JSON when `json` is set, else as `render` draws it.
fn emit<T: serde::Serialize>(
    json: bool,
    value: &T,
    render: impl FnOnce(&T) -> String,
) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        print!("{}", render(value));
    }
    Ok(())
}

fn print_ladder_report(rows: &[PathBuf], json: bool) -> Result<()> {
    use aftermine_driver::bot_ladder;
    let rows: Vec<bot_ladder::ScoredLadderRow> = bot_ladder::load_rows(rows)?;
    emit(
        json,
        &bot_ladder::build_report(&rows)?,
        bot_ladder::LadderReport::render,
    )
}

#[expect(clippy::too_many_lines, reason = "one arm per subcommand")]
fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::HomeReplays { out } => aftermine_driver::home_replays::record(&out)?,
        Cmd::Run {
            scenario,
            ticks,
            bots,
            all_bots,
            save_replay,
            map,
        } => {
            let mut scenario = runner::load_scenario(&scenario)?;
            if all_bots {
                aftermine_kit::bench::all_bots(&mut scenario);
            }
            let build = build_identity();
            let outcome = runner::run_scenario(
                &scenario,
                ticks,
                bots || all_bots,
                save_replay.is_some().then_some(&build),
            )?;
            if let (Some(path), Some(replay)) = (&save_replay, &outcome.replay) {
                replay.save(path)?;
                eprintln!(
                    "replay: {} ({} commands)",
                    path.display(),
                    replay.commands.len()
                );
            }
            let filter = StateFilter {
                map,
                ..StateFilter::default()
            };
            let view = aftermine_protocol::StateView::capture(&outcome.state, filter);
            println!("{}", serde_json::to_string_pretty(&view)?);
        }
        Cmd::BotEval {
            scenarios,
            jobs,
            ticks,
            stall_loop_limit,
            runs,
            personality_seed_base,
            difficulty,
            stance,
            opponent_difficulty,
            opponent_stance,
            same_personality_seed,
            paired,
            candidate,
            out,
            replay_dir,
            decision_trace_out,
        } => {
            let stall_loop_limit = (stall_loop_limit > 0).then_some(stall_loop_limit);
            let candidate = match candidate {
                Some(candidate) => candidate,
                None if out.is_some() || replay_dir.is_some() || decision_trace_out.is_some() => {
                    bail!(
                        "--candidate is required with --out, --replay-dir, or --decision-trace-out"
                    )
                }
                None => "ad-hoc".to_string(),
            };
            let matchup = aftermine_driver::bot_eval::ProfileMatchup {
                difficulty,
                stance,
                opponent_difficulty,
                opponent_stance,
                same_personality_seed,
            };
            let mut plans = Vec::new();
            for (scenario_index, scenario_name) in scenarios.iter().enumerate() {
                let source = runner::load_scenario(scenario_name)?;
                let personality_seed_base = personality_seed_base.unwrap_or(0);
                for run in 0..runs {
                    let profile_base = matchup.personality_seed_base_for_run(
                        personality_seed_base,
                        run,
                        source.players.len(),
                    )?;
                    for (leg, scenario) in aftermine_driver::bot_eval::configured_matchup_legs(
                        &source,
                        matchup,
                        profile_base,
                        paired,
                    )? {
                        let plan = aftermine_driver::bot_eval::EvaluationPlan::from_scenario(
                            scenario, leg,
                        )?;
                        let replay_path = replay_dir
                            .as_ref()
                            .map(|dir| {
                                aftermine_driver::bot_eval::evaluation_replay_filename(
                                    scenario_index,
                                    run,
                                    ticks,
                                    &candidate,
                                    &plan,
                                )
                                .map(|filename| dir.join(filename))
                            })
                            .transpose()?;
                        plan.scenario.build().with_context(|| {
                            format!(
                                "prevalidating bot evaluation scenario {scenario_name} run {run} {}",
                                plan.leg.name()
                            )
                        })?;
                        plans.push((plan, replay_path));
                    }
                }
            }

            let result = aftermine_driver::bot_eval::evaluate_batch(
                &plans,
                &aftermine_driver::bot_eval::EvaluationBatchOptions {
                    ticks,
                    stall_loop_limit,
                    candidate: &candidate,
                    jobs,
                    output: out.as_deref(),
                    trace_output: decision_trace_out.as_deref().map(PathBuf::as_path),
                },
            )?;
            let rows = result.rows;
            let trace_row_count = result.trace_rows;

            if let Some(path) = decision_trace_out {
                eprintln!(
                    "wrote {} bot decision trace rows to {}",
                    trace_row_count,
                    path.display()
                );
            }
            if let Some(path) = out {
                eprintln!(
                    "wrote {} bot evaluation rows to {}",
                    rows.len(),
                    path.display()
                );
            } else {
                for row in &rows {
                    println!("{}", serde_json::to_string(row)?);
                }
            }
        }
        Cmd::BotSummary { rows, json } => emit(
            json,
            &aftermine_driver::seat_summary::summarize(&rows)?,
            aftermine_driver::seat_summary::RowSummary::render,
        )?,
        Cmd::BotLadder {
            manifest: manifest_path,
            out,
            jobs,
            candidate,
            replay_dir,
            json,
        } => {
            use aftermine_driver::{bot_ladder, evaluation};
            let manifest = bot_ladder::LadderManifest::load(&manifest_path)?;
            let base = manifest_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            let legs = bot_ladder::expand(&manifest, &manifest.scenarios(base)?)?;
            let rows_path = evaluation::preflight_output(&out)?;
            let candidate = candidate.unwrap_or_else(default_candidate);
            eprintln!("bot-ladder {}: {} legs", manifest.name, legs.len());
            let rows = bot_ladder::run_ladder(
                &legs,
                manifest.tick_limit,
                &bot_ladder::LadderOptions {
                    candidate: &candidate,
                    jobs,
                    replay_dir: replay_dir.as_deref(),
                },
            )?;
            evaluation::publish_rows(&rows, &rows_path)?;
            eprintln!("wrote {}", rows_path.display());
            print_ladder_report(&[rows_path], json)?;
        }
        Cmd::BotLadderReport { rows, json } => print_ladder_report(&rows, json)?,
        Cmd::BotLadderDiff { base, branch, json } => {
            use aftermine_driver::ladder_diff;
            emit(
                json,
                &ladder_diff::diff(&ladder_diff::load(&base)?, &ladder_diff::load(&branch)?)?,
                ladder_diff::LadderDiff::render,
            )?;
        }
        Cmd::ReplayLedger { replays, json } => {
            let games = replays
                .iter()
                .map(|path| {
                    let replay = aftermine_kit::load_replay(path)
                        .with_context(|| format!("loading {}", path.display()))?;
                    aftermine_driver::replay_ledger::ledger(path, &replay)
                })
                .collect::<Result<Vec<_>>>()?;
            emit(json, &games, |games| {
                aftermine_driver::replay_ledger::render(games)
            })?;
        }
        Cmd::BotGauntlet {
            families,
            maps,
            difficulties,
            stances,
            seeds,
            tick_limit,
            jobs,
            out,
            replay_dir,
            json,
        } => {
            use aftermine_driver::bot_gauntlet;
            use std::io::Write as _;
            let maps = maps
                .iter()
                .map(|path| {
                    let scenario = runner::load_scenario(path)?;
                    let name = std::path::Path::new(path)
                        .file_stem()
                        .map_or_else(|| path.clone(), |stem| stem.to_string_lossy().into_owned());
                    Ok((name, scenario))
                })
                .collect::<Result<Vec<_>>>()?;
            let plan = bot_gauntlet::GauntletPlan {
                families: bot_gauntlet::families(&families)?,
                maps,
                difficulties,
                stances,
                seeds,
                tick_limit,
                replay_dir,
            };
            let rows = bot_gauntlet::run(&plan, jobs)?;
            if let Some(path) = out {
                let mut file = std::fs::File::create(&path)
                    .with_context(|| format!("creating {}", path.display()))?;
                for row in &rows {
                    writeln!(file, "{}", serde_json::to_string(row)?)?;
                }
            }
            let records = bot_gauntlet::records(&rows);
            emit(json, &records, |records| bot_gauntlet::report(records))?;
        }
        Cmd::BotFork {
            cases,
            seeds,
            jobs,
            cold,
            out,
        } => {
            use aftermine_driver::bot_fork;
            let text = std::fs::read_to_string(&cases)
                .with_context(|| format!("reading {}", cases.display()))?;
            let manifest: bot_fork::Manifest = serde_json::from_str(&text)
                .with_context(|| format!("parsing {}", cases.display()))?;
            let rows = bot_fork::run(&manifest, seeds, cold, jobs)?;
            if let Some(path) = out {
                let mut lines = String::new();
                for row in &rows {
                    lines.push_str(&serde_json::to_string(row)?);
                    lines.push('\n');
                }
                std::fs::write(&path, lines)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            print!("{}", bot_fork::report(&rows));
        }
        Cmd::BotPressure {
            dir,
            difficulties,
            seeds,
            no_mirror,
            jobs,
            json,
            replay_dir,
        } => {
            use aftermine_driver::bot_pressure;
            let outcomes = bot_pressure::run_all(
                &bot_pressure::load_all(&dir)?,
                &bot_pressure::variants(&difficulties, seeds, !no_mirror),
                jobs,
                replay_dir.as_deref(),
            )?;
            emit(json, &outcomes, |outcomes| bot_pressure::report(outcomes))?;
        }
        Cmd::FightLab {
            kinds,
            budgets,
            no_mixed,
            jobs,
            json,
            write,
            check,
        } => {
            use aftermine_driver::fight_lab;
            if write || check {
                let measured = fight_lab::chart(jobs)?;
                if check {
                    fight_lab::check(&measured)?;
                    println!("the counter chart is current");
                } else {
                    std::fs::write(fight_lab::CHART, fight_lab::chart_source(&measured))
                        .with_context(|| format!("writing {}", fight_lab::CHART))?;
                    println!("wrote {}", fight_lab::CHART);
                }
                return Ok(());
            }
            let kinds = kinds.unwrap_or_else(|| fight_lab::COMBAT.to_vec());
            let lab = fight_lab::Lab {
                matrix: fight_lab::matrix(&kinds, &budgets, jobs)?,
                guns: fight_lab::guns(&kinds, &aftermine_opponent::GUNS, &budgets, jobs)?,
                mixed: if no_mixed {
                    Vec::new()
                } else {
                    fight_lab::mixed(&fight_lab::presets(), jobs)?
                },
            };
            emit(json, &lab, fight_lab::report)?;
        }
        Cmd::TickScan {
            replay,
            window,
            top,
            passes,
            json,
        } => {
            let scan = aftermine_driver::tick_profile::scan(&replay, window, top, passes)?;
            emit(json, &scan, aftermine_driver::tick_profile::Scan::table)?;
        }
        Cmd::TickProfile {
            replay,
            from,
            ticks,
            seconds,
            top,
            focus,
            json,
        } => {
            let report = aftermine_driver::tick_profile::profile(
                &replay,
                from,
                ticks,
                seconds,
                focus.as_deref(),
            )?;
            emit(json, &report, |report| report.table(top))?;
        }
        Cmd::BotCost {
            workload,
            scenario,
            ticks,
            json,
            save_replay,
        } => {
            let (label, scenario, window) = match (workload, scenario, ticks) {
                (Some(workload), _, ticks) => (
                    workload.to_string(),
                    workload.scenario(),
                    ticks.unwrap_or(workload.ticks()),
                ),
                (None, Some(path), Some(window)) => {
                    let scenario = runner::load_scenario(&path)?;
                    (path, scenario, window)
                }
                _ => unreachable!("clap requires a workload, or --scenario with --ticks"),
            };
            let mut replay = save_replay.as_ref().map(|_| {
                aftermine_kit::GameReplay::new(
                    aftermine_sim::SIM_VERSION,
                    build_identity().label(),
                    scenario.clone(),
                )
            });
            let report =
                aftermine_driver::bot_cost::measure(&label, &scenario, window, replay.as_mut())?;
            if let (Some(path), Some(replay)) = (&save_replay, &replay) {
                replay.save(path)?;
                eprintln!("replay: {}", path.display());
            }
            emit(json, &report, aftermine_driver::bot_cost::CostReport::table)?;
        }
        Cmd::Replay {
            path,
            ticks,
            until,
            expect_hash,
            hash_every,
            allow_long,
        } => {
            let replay = aftermine_kit::load_replay(&path)?;
            let mut events = 0u64;
            let state =
                runner::run_replay_observed(&replay, ticks, until, allow_long, |state, report| {
                    let Some(every) = hash_every else {
                        return;
                    };
                    events = chassis::hash::state_hash(&(events, report));
                    if state.current_tick().is_multiple_of(every.get()) {
                        println!(
                            "{}",
                            serde_json::json!({
                                "tick": state.current_tick(),
                                "hash": hash_hex(state.hash()),
                                "events": hash_hex(events),
                            })
                        );
                    }
                })?;
            let hash = hash_hex(state.hash());
            let mut summary = serde_json::json!({
                "tick": state.current_tick(),
                "hash": hash,
                "result": state.result(),
                "commands": replay.commands.len(),
            });
            if hash_every.is_some() {
                summary["events"] = hash_hex(events).into();
            }
            println!("{summary}");
            if let Some(expected) = expect_hash
                && expected != hash
            {
                bail!("hash mismatch: expected {expected}, got {hash}");
            }
        }
        Cmd::ReplayTrace {
            path,
            seat,
            from,
            to,
        } => {
            let replay = aftermine_kit::load_replay(&path)
                .map_err(|err| anyhow::anyhow!("loading {}: {err}", path.display()))?;
            let build = build_identity().label();
            if replay.meta.build != build || build.ends_with("-dirty") {
                eprintln!(
                    "note: the replay was recorded by {} and this is {build}; \
                     a bot that would play differently is refused at its first divergence",
                    replay.meta.build
                );
            }
            let mut out = std::io::stdout().lock();
            aftermine_driver::replay_trace::trace(
                &replay,
                aftermine_sim::PlayerId(seat),
                from..=to,
                |row| {
                    use std::io::Write as _;
                    serde_json::to_writer(&mut out, row)?;
                    writeln!(out)?;
                    Ok(())
                },
            )?;
        }
        Cmd::ReplayInspect {
            path,
            ticks,
            fog_seat,
            map,
        } => {
            let replay = aftermine_kit::load_replay(&path)
                .with_context(|| format!("loading {}", path.display()))?;
            let inspection = aftermine_driver::replay_inspect::inspect(
                &replay,
                &ticks,
                fog_seat.map(aftermine_sim::PlayerId),
                map,
            )?;
            println!("{}", serde_json::to_string_pretty(&inspection)?);
        }
        Cmd::ReplaySummary {
            path,
            until,
            every,
            json,
            minimaps,
        } => {
            let replay = aftermine_kit::load_replay(&path)
                .with_context(|| format!("loading {}", path.display()))?;
            let opts = aftermine_driver::replay_summary::SummaryOptions {
                until,
                every,
                minimaps: match minimaps.as_str() {
                    "all" => aftermine_driver::replay_summary::MinimapMode::All,
                    "none" => aftermine_driver::replay_summary::MinimapMode::None,
                    _ => aftermine_driver::replay_summary::MinimapMode::Sparse,
                },
            };
            let report = aftermine_driver::replay_summary::summarize(&replay, &opts)?;
            emit(
                json,
                &report,
                aftermine_driver::replay_summary::SummaryReport::render,
            )?;
        }
        Cmd::Render {
            scenario,
            ticks,
            bots,
            all_bots,
            out,
        } => {
            let mut scenario = runner::load_scenario(&scenario)?;
            if all_bots {
                aftermine_kit::bench::all_bots(&mut scenario);
            }
            let outcome = runner::run_scenario(&scenario, ticks, bots || all_bots, None)?;
            render::save_png(&outcome.state, &out)?;
            eprintln!("wrote {}", out.display());
        }
        Cmd::Bench { units, ticks } => {
            let scenario = aftermine_kit::bench::mass_battle(units);
            let mut state = scenario.build()?;
            aftermine_kit::bench::engage(&mut state);
            let start = std::time::Instant::now();
            let mut ran: u64 = 0;
            let mut tick_ns: Vec<u64> = Vec::with_capacity(ticks as usize);
            for _ in 0..ticks {
                if state.result().is_some() {
                    break;
                }
                let tick_start = std::time::Instant::now();
                state.tick(&[]);
                tick_ns.push(
                    u64::try_from(tick_start.elapsed().as_nanos())
                        .expect("durations fit in u64 nanoseconds"),
                );
                ran += 1;
            }
            let secs = start.elapsed().as_secs_f64();
            let decided = if state.result().is_some() {
                format!(" — decided at tick {}", state.current_tick())
            } else {
                String::new()
            };
            println!(
                "bench: {} units x {ran} of {ticks} requested ticks in {secs:.2}s \
                 = {:.0} ticks/s{decided} (hash {:#x})",
                units * 2,
                (ran as f64) / secs,
                state.hash(),
            );
            println!("bench-latency: whole tick {}", latency_summary(&tick_ns));
        }
        Cmd::MapAudit { scenario, json } => {
            let scenario = runner::load_scenario(&scenario)?;
            let audit = aftermine_driver::audit::audit(&scenario)?;
            emit(json, &audit, aftermine_driver::audit::MapAudit::table)?;
        }
        Cmd::ReplayStats { path, every } => {
            let replay = aftermine_kit::load_replay(&path)
                .with_context(|| format!("loading {}", path.display()))?;
            let stats = aftermine_kit::stats::compute(&replay, every)?;
            println!("{}", serde_json::to_string_pretty(&stats)?);
        }
        Cmd::Live { addr, cmd } => {
            if let LiveCmd::CaptureSequence {
                frames,
                ticks_between,
                present,
                out,
            } = cmd
            {
                return capture_sequence(&addr, frames, ticks_between, present, &out);
            }
            if let LiveCmd::Digest { player, map } = cmd {
                let terrain = map
                    .map(|path| {
                        runner::load_scenario(&path.to_string_lossy())?
                            .build()
                            .context("building the scenario's map")
                    })
                    .transpose()?;
                let mut client = Client::connect(&addr)?;
                let Reply::Fog(view) = client.call(aftermine_protocol::Request::QueryFogView {
                    player: aftermine_sim::PlayerId(player),
                })?
                else {
                    bail!("the session answered a fog query with something else");
                };
                print!(
                    "{}",
                    aftermine_driver::digest::render(
                        &view,
                        terrain.as_ref().map(aftermine_sim::State::map)
                    )
                );
                return Ok(());
            }
            // Parse everything before touching the socket: a typo'd tile
            // should fail fast, not after connecting to a live game.
            let requests = match cmd {
                LiveCmd::AttackBuilding {
                    squad,
                    target: None,
                    at: Some(at),
                } => {
                    let mut client = Client::connect(&addr)?;
                    let Reply::Fog(view) =
                        client.call(aftermine_protocol::Request::QueryFogView {
                            player: squad.player(),
                        })?
                    else {
                        bail!("the session answered a fog query with something else");
                    };
                    vec![live_cli::attack_at(squad, &at, &view)?]
                }
                cmd => live_requests(cmd)?,
            };
            let mut client = Client::connect(&addr)?;
            let mut last: Option<Reply> = None;
            let total = requests.len();
            for (sent, request) in requests.into_iter().enumerate() {
                match client.call(request) {
                    Ok(reply) => last = Some(reply),
                    // A batch such as `train --count` keeps what went
                    // through; say how much did.
                    Err(error) if sent > 0 => {
                        anyhow::bail!("{sent} of {total} sent; the next was refused: {error:#}")
                    }
                    Err(error) => return Err(error),
                }
            }
            match last {
                Some(Reply::Played(played)) => {
                    print!("{}", aftermine_driver::digest::played(&played));
                }
                Some(reply) => println!("{}", serde_json::to_string_pretty(&reply)?),
                None => {}
            }
        }
        Cmd::ProfileShell {
            replay,
            from,
            to,
            speed,
            port,
            dev,
        } => {
            let report =
                aftermine_driver::profile::run(&aftermine_driver::profile::ProfileOptions {
                    replay: &replay,
                    from,
                    to,
                    speed,
                    port,
                    dev,
                })?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Cmd::ProfileGraphics {
            only,
            trials,
            out,
            compare,
            gpu,
            skip,
            natural_clocks,
            port,
            dev,
        } => {
            use aftermine_driver::profile_graphics::{self, GraphicsOptions, GraphicsReport};
            let baseline: Option<GraphicsReport> = compare
                .as_ref()
                .map(|path| {
                    let text = std::fs::read_to_string(path)
                        .with_context(|| format!("reading {}", path.display()))?;
                    serde_json::from_str(&text)
                        .with_context(|| format!("parsing {}", path.display()))
                })
                .transpose()?;
            let report = profile_graphics::run(&GraphicsOptions {
                only: only.as_deref(),
                trials,
                port,
                dev,
                gpu,
                skip: &skip,
                natural_clocks,
            })?;
            if let Some(path) = &out {
                std::fs::write(path, serde_json::to_string_pretty(&report)?)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            print!("{}", profile_graphics::render(&report, baseline.as_ref()));
        }
        Cmd::Session {
            port,
            scenario,
            idle_timeout,
            player,
            difficulty,
            stance,
            personality_seed,
            tick_limit,
            replay_out,
            min_step,
            orders_per_minute,
        } => {
            let playtest = replay_out.filter(|_| !player.is_empty()).map(|replay_out| {
                aftermine_driver::session::PlaytestSetup {
                    playtest: aftermine_driver::session::Playtest {
                        seats: player
                            .iter()
                            .map(|seat| aftermine_sim::PlayerId(*seat))
                            .collect(),
                        tick_limit,
                        replay_out,
                        min_step,
                        orders_per_minute,
                    },
                    difficulty,
                    stance,
                    personality_seed_base: personality_seed,
                }
            });
            aftermine_driver::session::serve(
                port,
                &scenario,
                std::time::Duration::from_secs(idle_timeout),
                playtest,
            )?;
        }
        Cmd::Rules => print!("{}", aftermine_driver::rules::sheet()),
        Cmd::Smoke { addr, spawn } => smoke::run(&addr, spawn)?,
        Cmd::Shots {
            port,
            bless,
            dir,
            threshold,
        } => aftermine_driver::shots::run(port, bless, &dir, threshold)?,
        Cmd::Ipad { device, list } => {
            aftermine_driver::device::run(Family::Ipad, device.as_deref(), list)?;
        }
        Cmd::Tv { device, list } => {
            aftermine_driver::device::run(Family::Tv, device.as_deref(), list)?;
        }
        Cmd::Mac => aftermine_driver::mac::run()?,
    }
    Ok(())
}

#[cfg(test)]
mod tests;
