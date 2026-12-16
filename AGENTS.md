# Agent instructions

Aftermine is a 2D RTS and an experiment in agent-assisted game development. Keep
the architecture legible: a pure deterministic simulation, a thin native shell,
and a harness that can inspect the same game headlessly or through the real
window.

## Start here

Read the README for the crate you are changing:

| Crate                                              | Responsibility                                                                                                                                                                                                         |
| -------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`chassis`](chassis/README.md)                     | Reusable deterministic primitives. No game rules or engine dependencies.                                                                                                                                               |
| [`aftermine-sim`](sim/README.md)                   | Game rules and player-knowledge projection.                                                                                                                                                                            |
| [`aftermine-opponent`](opponent/README.md)         | Reactive, best-effort opponent controller.                                                                                                                                                                             |
| [`aftermine-protocol`](protocol/README.md)         | Debug wire types, framing, input events, and state views.                                                                                                                                                              |
| [`aftermine-kit`](kit/README.md)                   | Shared replay, statistics, fixture, and CPU-rendering services.                                                                                                                                                        |
| [`aftermine-net`](net/README.md)                   | Lockstep multiplayer: wire messages, session core, start barrier, and TCP transport.                                                                                                                                   |
| [`aftermine-apple-bridge`](apple-bridge/README.md) | Every Objective-C call into Apple's frameworks: iCloud Drive files, the key-value store, the CloudKit mirror, user defaults, web links, the idle timer, background time and the audio session; the only `unsafe` code. |
| [`aftermine-shell`](shell/README.md)               | Macroquad input, UI, rendering, audio, persistence, and live session.                                                                                                                                                  |
| [`aftermine-driver`](driver/README.md)             | Headless runner, inspectors, map audit, live client, profiling, and smoke QA.                                                                                                                                          |

Contracts live in `docs/simulation-architecture.md`,
`docs/shell-architecture.md` and `docs/netplay-architecture.md`.
`aftermine-opponent` is specified in `docs/aftermine-opponent.md`.

## Keep instructions in their proper place

`AGENTS.md` is not a catch-all. Keep only repository-wide invariants,
boundaries, required gates, and workflow rules here.

Canonical skills live under `.agents/skills/`; `.claude/skills/` contains
relative links to the same directories. Skills describe their own scope and
trigger conditions. Read and follow the matching skill when a task calls for
one; do not duplicate a skill catalog here.

Put detailed or repeatable procedures in a focused skill. Keep history in
version control and pull requests.

## Documentation

The root README is for players and new contributors: what the game is, how to
run it, the core controls and the workspace layout. A crate README gives its
purpose, its main modules in a line or two each, its boundaries and its
development commands. It does not describe individual game rules or bot
behavior. Architecture documents state the contracts a change must keep, not how
the code currently meets them. Skills hold general procedures, not notes about
one feature. Do not commit work logs, dated progress notes or approval
write-ups.

When a change makes a documented claim wrong, fix or remove the claim. Do not
add a paragraph describing a new feature's rules; the code, its tests and the
in-game Roster carry those.

## Player-facing text

Player-facing text says **unit** for anything a player trains and **structure**
for anything a player places and builds. "Building" appears only as a verb, and
"machine" only in lore such as the tagline, where it means the dead world's
machines. Code identifiers such as `BuildingKind` keep their names.

Screen and dialog titles, and small labels over a value, column, section or
card, are all caps. Everything else a player reads or presses is sentence case;
names such as Foundry and acronyms such as LAN keep their capitals. The report
before the first Home is a machine's printout and is all caps. Titles draw
through `menu::draw_title` or `menu::draw_page_heading`, so no screen picks a
title size. Drawn text takes its size from `theme::Type`, and `typography::fit`
only shrinks to a `Type`. `shell/src/typography/casing_tests.rs` reads the
source and fails on a new violation; it does not trace sizes through struct
fields or parameters.

When a change alters a unit or structure, check that its Roster page still reads
true. The Roster says what a player needs to choose and use each kind, in plain
words with numbers taken from the stats table. It is not a place to describe
your change or how the code works.

## Architecture and Rust quality

For a substantive change, establish who owns the data and when it expires,
whether it can be derived, how its cost scales with seats/units/map size, which
observable contract proves it works, and which existing mechanism it replaces or
extends. Apply these questions proportionately; trivial edits need no design
report.

Use enums for mutually exclusive states and required fields for facts a state
always needs; keep independent facts separate. Keep mutation and public APIs
narrow; prefer concrete interfaces until multiple real consumers justify
abstraction. Borrow shared inputs where practical, and justify retained data and
costly clones through ownership or measured need. Clippy and coverage support
review; they do not establish architectural quality.

Consider deterministic parallelism for expensive independent work after removing
duplication: frozen inputs, private mutable scratch, fixed work allowances and
canonical result ordering. Admission and shared mutation remain ordered; measure
overhead and contention before adding workers. `aftermine-opponent` keeps its
work cheap instead: beyond the existing per-seat execution, it adds parallelism
only where a profile shows a real win.

## Determinism contract

The target is strict: **the same scenario plus the same command log produces
bit-identical state on every run and platform.**

- `chassis`, `aftermine-sim`, and `aftermine-opponent` contain no floating-point
  arithmetic. Use `chassis::fx::Fx`; floats are presentation-only.
- Never depend on `HashMap` or `HashSet` iteration for an outcome. Use complete,
  stable ordering. Geometric ties must also preserve the documented symmetry:
  use the existing query-, footprint-, or owner-relative ranks instead of
  introducing absolute id or row-major preferences.
- Once a `Scenario` exists, all outcome-relevant randomness comes from
  `chassis::rng::Pcg32` and a recorded seed or documented stream. Never consult
  time, threads, the OS, or ambient entropy during a match. The shell may use
  ambient entropy only to choose fresh opponent personality seeds before
  constructing a New Match scenario; those exact values must be recorded in it.
- `State::tick(&[PlayerCommand])` is the only game-state transition. Mouse,
  touch, bot, replay, and debug input all stage recorded commands.
- Simulation time is ticks only. Rendering, audio, presentation caches, debug
  reads and frame timing are observational.
- Preserve documented parity when a pass alternates direction for fairness.

## State and session boundaries

- Keep `State` fields private. Add a narrow immutable accessor instead of
  exposing or mutating internal collections.
- `State::validate_invariants` is the deserialization trust boundary. For each
  new serialized field, decide its invariants and cover reachable round trips
  plus meaningful malformed states. Reuse tests of the owning invariant rather
  than adding one assertion per field or duplicating Serde's primitive checks. A
  check that bounds a saved value by a stat also gets its adjustment in
  `sim/src/state/conform.rs` where one can be made, or saves from before that
  stat was lowered stop loading.
- Rejected commands leave authoritative state unchanged. Preserve set semantics
  by sorting and deduplicating id lists at dispatch.
- Player saves restore validated session checkpoints without executing history.
  Replays retain world origins and commands. Tick `N` is the state before
  commands stamped `N` execute; restoration never adds a hidden mutation.
- Controller checkpoints hold exactly the non-derivable state the
  `aftermine-opponent` specification lists; scenario-derived data rebuilds from
  the bound scenario. Controller validation rejects state that could panic or
  cause unbounded work; a forged value that only changes play is accepted. A new
  checkpoint field needs a design review.
- Player knowledge has two fog-honest projections: `aftermine_protocol::FogView`
  for players and agents, and
  `aftermine_sim::observation::ObservationData::fog_honest` for bots. A parity
  test in `protocol/src/view/tests.rs` keeps them in agreement; change both
  together. Omniscient QA views must never feed a bot or player decision.
- Live, playback, and headless sessions share
  `aftermine_protocol::DebugSession`. Explicitly refuse unsupported capabilities
  instead of faking them.
- Hardware and injected input enter through the same semantic event funnel and
  use logical coordinates. Apply DPI conversion only at the hardware adapter.

## Fair opponent contract

A bot is a command source, not an alternate ruleset. It receives fog-honest
information and shares human costs, prerequisites, queues, caps, build times,
movement, combat, and economy. Never hide bot-only income, vision, stats, legal
actions, or construction privileges behind controller code.

[`docs/aftermine-opponent.md`](docs/aftermine-opponent.md) is normative for
`aftermine-opponent`, the reactive best-effort opponent. Work on that crate
follows its specification and the aftermine-opponent skill. It must not
introduce exact cross-domain allocation, production forecasts, plan search or
planning state that spans decisions. Personality influences both cross-domain
investment and execution within a funded domain, but never access to
information, strategies, units, commands, or rules. Its counts come from need: a
constant may bound computation or model a difficulty, stance or personality
limit, never what the bot owns or sends.

Every bot seat of a normal match runs `aftermine-opponent`. Scrapheap, Salvage,
Standard, Veteran, and Prime alter fair macro competence plus cognitive and
execution limits: reaction time, attention, the margin an attack must bring,
estimate accuracy, and how well a seat attacks, focuses fire, and lifts. Turtle,
Balanced, and Aggressive bound its strategic posture. A deterministic per-seat
seed varies air, siege, support, fortification, greed, and guile priorities; it
never changes capabilities or unit strength.

Every difficulty retains the complete strategic repertoire. Automated metrics
surface candidates and failures; human play and replay judgment decide whether
behavior is credible or fun.

## Validation

Run focused tests while developing. The full validation gates run locally or
through the PR's CI:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
npx --yes prettier@3.9.6 --check "**/*.md"
.github/coverage.sh
```

Do not poll GitHub PR checks unless the user explicitly asks. While the PR's CI
is running a check, do not run the same check locally unless the user explicitly
asks. Stop any duplicate local run and leave that validation to CI. Report
pending checks as pending; do not wait for or repeatedly fetch their status.

Do not weaken a gate to pass it. Fix the implementation or discuss why the
contract is wrong.

The coverage script builds once for both gates: the unit gate counts library and
binary unit tests, and the combined gate adds the integration suites. The
combined gate skips the representative-map integrity soak because LLVM
instrumentation makes it expensive while adding little line coverage.
`cargo test --workspace --locked` runs it; the exhaustive all-map integrity soak
is opt-in. Compact controller contracts run under combined coverage.

Both floors measure production code. A module's unit tests live in a child
`tests.rs` or `*_tests.rs` file, never an inline `mod tests { … }`;
cargo-llvm-cov's default filter skips those files and everything under `tests/`.
A driver test fails on an inline or counted test module, and on any other
test-only item in a production file, imports aside, that its list of seams does
not name.

The `aftermine-sim` integration suite compiles into one test binary: modules of
`tests/integration/main.rs`, whose guard test fails on an undeclared file. Add
new suites there rather than as separate files under `tests/`; each extra binary
recompiles and relinks against the workspace.

Hash fixtures supplement explicit behavior assertions in small, staged
scenarios. Do not pin autonomous match histories or require particular
personalities to win by a deadline. Stage the prerequisites for controller
decisions directly, and retain longer tests when the lifecycle, integrity, or
symmetry relationship itself needs that history.

Repeated builds, tests, and coverage runs accumulate incremental, profile, and
instrumented artifacts under `target/`; this can consume tens of gigabytes over
time. Run `cargo clean` at convenient checkpoints when disk space is tight or
after a heavy validation cycle, accepting that the next build will start cold.

Prettier covers every nonignored Markdown file, including the hidden canonical
skill files. Format Markdown with `npx --yes prettier@3.9.6 --write "**/*.md"`;
do not maintain wrapping by hand.

When a skill changes, validate every canonical skill directory. The
`.claude/skills/` entries are aliases and are not validated separately.

```sh
for skill_file in .agents/skills/*/SKILL.md; do
  skill_dir="${skill_file%/SKILL.md}"
  uvx --from skills-ref==0.1.1 agentskills validate "$skill_dir"
done
```

When assets or generators change, also run their deterministic checks:

```sh
uv run tools/gen_sprites.py --check
uv run --with 'pillow==12.3.0' --with 'pyoxipng==9.1.1' \
  -m unittest tools.test_gen_sprites tools.test_production_sprite_sources \
  tools.test_gen_icon
uv run tools/gen_wordmark.py --check
uv run --with 'pillow==12.3.0' -m unittest tools.test_gen_wordmark
uv run tools/gen_sounds.py --check
uv run --with 'numpy==2.5.1' --with 'scipy==1.18.0' \
  --with 'soundfile==0.14.0' -m unittest tools.test_gen_sounds
uv run tools/gen_music.py --check
uv run --python 3.12 --with 'llvmlite==0.50.0' --with 'numba==0.68.1' \
  --with 'numpy==2.5.4' --with 'pyloudnorm==0.2.0' --with 'scipy==1.18.1' \
  --with 'soundfile==0.14.0' -m unittest tools.test_gen_music
```

When `Cargo.lock` changes, regenerate the license notices every bundle ships
with `sh tools/gen_notices.sh` (cargo-about 0.9.2). CI runs it with `--check`.

When `tools/release_check.py` changes, run
`uv run -m unittest tools.test_release_check`.

Use the real native shell for UI, input, animation, sound, and visual claims.
CPU screenshots prove schematic state, not presentation quality.

## Hashes, goldens, and versions

Replays and fixtures from other builds are not supported. Never add code that
reads an older format, and change a version only in a release candidate.
Settings and player saves are the exceptions: each setting that still reads is
kept, and a save from another sim loads once its world is fitted to today's
stats. [`docs/versioning.md`](docs/versioning.md) lists each version, what it
gates, and how a release moves it.

- Keep `driver/tests/goldens/state-hashes.json` as the cheap sim-drift tripwire.
  Its `stats#` rows fingerprint every unit and structure table and
  `stats::RULES`, so a balance change moves one even when no staged fight uses
  the number. When a change moves its rows, inspect the drift, re-bless at the
  same version with
  `BLESS=1 BLESS_SAME_VERSION=1 cargo test -p aftermine-driver --locked`, and
  name the moved rows and the reason in the PR.
- Fixtures driven only by `aftermine-opponent` live in their own file and
  re-bless with `BLESS=1` alone; report a ladder-smoke comparison against the
  base at handoff.
- Inspect changed PNGs. A green golden test cannot prove that art or layout is
  good.
- A new `Command` variant must enter the fuzz generator's compiler-held tag
  surface and receive reach assertions.
- `shell/src/assets.rs` and `assets/sprites/atlas.json` remain a bijection over
  every sprite key the shell resolves.

## Repository workflow

- Never commit directly to `main`. Unless the user names a branch, use
  `cjl/<type>/<brief-description>`.
- Use signed conventional commits such as `fix(sim): validate extractor sites`.
  Do not add `Co-Authored-By` lines.
- Do not amend or force-push a branch that has been pushed for review. Add a new
  commit and push normally unless the user explicitly says otherwise.
- Preserve unrelated tracked, staged, and untracked work. Inspect the index and
  worktree before committing.
- Keep Rust rustfmt-formatted, Clippy-clean, and rustdoc-clean. Fix code rather
  than suppressing a useful lint.
- Comments explain constraints and non-obvious failure modes. They are not a
  diary, changelog, training narrative, or substitute for names and structure.
- Pin GitHub Actions to full commit SHAs and leave the release tag as a comment.
- Keep screenshots, replays, generated review banks, and experiments out of
  production commits unless the user explicitly promotes them.

## Generated assets

`tools/gen_sprites.py`, `tools/gen_wordmark.py`, `tools/gen_sounds.py` and
`tools/gen_music.py` own production assets, and `aftermine-driver home-replays`
owns the recordings in `assets/home`. Generate experiments into a review
directory, preserve approved files byte-for-byte, and never hand-edit the
generated atlas or checked-in sounds. Productionize only assets the user
explicitly approves. The visual and sound skills define the detailed workflow.

## Cross-cutting pitfalls

- tiny-skia can assert on anti-aliased sub-pixel rectangles; keep AA off for
  tiny fills such as CPU-rendered health bars.
- A first attack may land on the command tick; event tests must retain that
  tick's `TickReport`.
- Fixed-point conversion to `i32` truncates toward zero. Use
  `TilePos::containing` for tile math.
- Macroquad windows on macOS run on the main thread. Socket work crosses into
  the frame loop by channel.
- A paused shell stages socket commands for the next tick. Advance one tick
  before asserting their effects.
