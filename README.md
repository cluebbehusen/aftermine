# Aftermine

Aftermine is a 2D real-time strategy game about autonomous machines salvaging an
exhausted mining world. Rival machine crews compete for the last useful scrap at
the bottom of abandoned open-pit quarries. It runs on Mac, iPad, Apple TV,
Windows and Linux. Its website is [aftermine.app](https://aftermine.app).

![A battle in Aftermine](docs/screenshot.png)

I designed and built Aftermine with help from AI coding agents, as an experiment
in AI-assisted game development. The game is built around a pure deterministic
simulation, a thin graphical shell, and a driver that can inspect or play
matches without a person at the keyboard. That architecture makes bugs
reproducible and lets every live match become a replay.

## Play

Building Aftermine requires a current Rust toolchain. From the repository root:

```sh
cargo run -p aftermine-shell --release
```

To play on an iPad or Apple TV, or on a Mac with saves in iCloud Drive, see
[the iPad, Apple TV and Mac apps](shell/README.md#ipad-apple-tv-and-mac-apps).
The package workflow in GitHub Actions builds the Windows and Linux packages.

## The game

Harvesters gather scrap, bring it back to a Foundry and build structures with
it, and production structures turn it into an army. Battles leave wrecks that
workers salvage for more scrap. Destroy every enemy Foundry to win.

- Duels, team games and free-for-alls, against bots or with friends over a local
  network.
- Bots in five difficulties and three stances (Turtle, Balanced and Aggressive),
  each with a seeded personality. They play by the same rules as you, with no
  extra income, vision or units; the
  [opponent specification](docs/aftermine-opponent.md) describes how they play.
- Fog of war, ground and air units, artillery, stealth, missile strikes and
  interceptors, and two experimental units, the Maw and the Roc.

The tutorial teaches the basics, and the in-game Roster lists every unit and
structure with its cost, weapons and prerequisites.

## Controls

Aftermine plays with a mouse and keyboard, with touch on iPad (where a keyboard
and mouse or trackpad also work), or with a controller on any platform. On Apple
TV the Siri Remote works the menus, but playing a match needs a game controller.
The tutorial teaches the controls, and keys can be rebound in Settings >
Controls.

## Saves and replays

Continue resumes the latest autosave or named save, paused where it stopped.
Finished matches are kept as replays you can watch and scrub from the Replays
shelf. Saves from earlier builds still load. Replays recorded under other game
rules don't play; [`docs/versioning.md`](docs/versioning.md) explains when the
rules' version changes.

## LAN play

The host switches match setup to LAN, which opens the other seats and shows the
address to join. Other players pick Join match and choose the host from the
list, or type its address. Tailscale and other routed networks need the typed
address. Copies of a release play together when they share its game rules, and
builds from source need the same commit.

## Architecture

Each crate owns one layer of the game and has its own README with its purpose,
main modules and development commands.

- [`chassis/`](chassis/README.md) is the reusable deterministic-simulation
  foundation: fixed-point geometry, stable randomness and hashing, pathfinding,
  replay records, and durable writes. It contains no Aftermine rules or
  rendering.
- [`sim/`](sim/README.md) is `aftermine-sim`, the pure headless game. It owns
  every rule; `State::tick(&[PlayerCommand])` is its only state transition.
- [`opponent/`](opponent/README.md) is `aftermine-opponent`, the reactive,
  best-effort opponent every bot seat runs. It reads simulation-owned,
  fog-honest observations and keeps policy outside the rules.
- [`protocol/`](protocol/README.md) defines the JSON-lines debug contract,
  hardware-neutral input events, state views, fog-honest views, and transport
  shared by live and windowless sessions.
- [`net/`](net/README.md) is `aftermine-net`, lockstep multiplayer: the
  messages, the host and client sessions, and the TCP and UDP transport.
- [`kit/`](kit/README.md) contains Aftermine-specific services shared by the
  shell and driver, including headless running, replay playback, statistics,
  combat fixtures, and the deterministic CPU renderer.
- [`shell/`](shell/README.md) is the playable Macroquad application. It owns
  input, UI, rendering, audio, persistence, and the live debug server, but may
  affect a match only by staging recorded commands.
- [`driver/`](driver/README.md) is the headless and live QA harness. It runs and
  inspects matches and replays, audits maps, drives the real shell, profiles
  frames, and serves the same protocol without a window.

Supporting directories:

- [`scenarios/`](scenarios/) contains shipped match definitions and ASCII maps.
- [`assets/`](assets/) contains the production sprites, sounds, music, fonts,
  icons and the match recordings Home plays.
- [`site/`](site/) is [aftermine.app](https://aftermine.app): the home, support,
  privacy and license pages.
- [`tools/`](tools/) contains deterministic asset generators and review tools.
- [`.agents/skills/`](.agents/skills/) contains procedures for simulation work,
  the opponent, live QA, maps, visual assets and sound.

The core rule is:

> The same scenario and command log must produce a bit-identical state on every
> run and every supported platform.

Simulation code uses fixed-point arithmetic and explicitly ordered choices.
Humans, bots, replays, and the debug socket all submit the same tick-stamped
commands. Rendering and audio observe the result; they never feed back into it.

The contracts each layer keeps are in
[`docs/simulation-architecture.md`](docs/simulation-architecture.md),
[`docs/shell-architecture.md`](docs/shell-architecture.md) and
[`docs/netplay-architecture.md`](docs/netplay-architecture.md).

## Development

Common Rust checks (the complete gates, including coverage, are in
[AGENTS.md](AGENTS.md#validation)):

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
```

The driver is the main inspection surface:

```sh
cargo run -p aftermine-driver -- --help
cargo run -p aftermine-driver -- run scenarios/smelter-yard.json --ticks 12000 --all-bots --map
cargo run -p aftermine-driver -- bot-eval skirmish --difficulty prime --stance balanced --paired
cargo run -p aftermine-driver -- replay-summary replays/match.json --minimaps sparse
cargo run -p aftermine-driver -- smoke --spawn
```

Use the headless runner for exact simulation questions and the native shell for
input, layout, animation, sound, or visual judgment. Aggregate match numbers can
find suspicious games; they cannot establish that a match was fun. Read the
replay summary, watch representative replays, and play changes yourself before
promoting them.

Repository invariants, workflow rules, and versioning live in
[`AGENTS.md`](AGENTS.md). Repeatable procedures live in self-describing skills
under [`.agents/skills/`](.agents/skills/).

## Project status

Aftermine is playable on Mac, iPad, Apple TV, Windows and Linux, and hasn't been
released yet.

Built with [Macroquad](https://macroquad.rs/),
[`kira`](https://crates.io/crates/kira),
[`fixed`](https://crates.io/crates/fixed), and
[`tiny-skia`](https://crates.io/crates/tiny-skia).

## License

Aftermine is open source under the [MIT license](LICENSE).
[`assets/licenses/third-party.txt`](assets/licenses/third-party.txt) holds the
notices for the crates the game links, and the Chakra Petch font is under the
[SIL Open Font License](assets/fonts/OFL.txt).
