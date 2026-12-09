# Versioning

Aftermine is pre-launch. Files and peers from other builds are not supported,
and every version below stays at its initial value until launch. Each version
already has the job it will need afterwards.

| Version                           | Defined in                                                                               | Gates                                                                                                                                                                                                                                                                                                                      |
| --------------------------------- | ---------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Package version                   | `Cargo.toml`                                                                             | Nothing. Players see it, and the iOS and macOS bundles use it as their version string.                                                                                                                                                                                                                                     |
| Bundle build number               | `git rev-list --count HEAD`, stamped by `apple/build_rust.sh`                            | App Store Connect, which needs a higher build number for each upload.                                                                                                                                                                                                                                                      |
| Build commit                      | `build-support/identity.rs`                                                              | Netplay Hello before launch. Replays, player saves and diagnostic reports record it, marked dirty for local changes, as provenance only.                                                                                                                                                                                   |
| `aftermine_sim::SIM_VERSION`      | `sim/src/lib.rs`                                                                         | Replays recorded by another sim are refused, and netplay Hello compares it. A player save from another sim loads with values over today's limits brought down to them. Hash fixtures carry it as a stamp.                                                                                                                  |
| `aftermine_net::PROTOCOL_VERSION` | `net/src/lib.rs`                                                                         | Netplay Hello.                                                                                                                                                                                                                                                                                                             |
| Save format                       | `shell/src/saved_game.rs`                                                                | `.amsave` files.                                                                                                                                                                                                                                                                                                           |
| Replay format                     | `kit/src/replay.rs`                                                                      | `.amreplay` files.                                                                                                                                                                                                                                                                                                         |
| Session checkpoint revision       | `kit/src/checkpoint.rs`                                                                  | Session checkpoints inside player saves. It moves only when a saved value changes meaning, since a save from another sim loads whenever it still reads and passes the checks.                                                                                                                                              |
| Settings format                   | `shell/src/config.rs`                                                                    | The settings file, where a mismatch falls back to defaults, and the names of the settings it keeps in iCloud, so another format never reads them. Within one format each setting loads on its own, and one the file lacks or cannot read takes its default, so adding, removing or retyping a setting needs no new format. |
| `OBSERVATION_VERSION`             | `sim/src/observation.rs`                                                                 | Nothing yet. It labels bot observations for consumers outside the game.                                                                                                                                                                                                                                                    |
| Driver report versions            | `driver/src/replay_inspect.rs`, `driver/src/replay_summary.rs`, `driver/src/bot_eval.rs` | Nothing. They label JSON reports for scripts.                                                                                                                                                                                                                                                                              |

Each file type carries one format number, owned by the code that writes it.
Replays also check the sim version.

Only builds archived from `main` go to App Store Connect: the commit count rises
along `main` but can repeat across branches.

## Before launch

- Never change a version, and never add code that reads another build's files.
  Settings and player saves are the exceptions: each setting that still reads is
  kept, and a save from another sim loads once its world is fitted to today's
  stats.
- When a change moves a row of `driver/tests/goldens/state-hashes.json`,
  re-bless at the same version with
  `BLESS=1 BLESS_SAME_VERSION=1 cargo test -p aftermine-driver --locked` and
  name the moved rows and the reason in the PR. Opponent fixtures re-bless with
  `BLESS=1` alone.
- Netplay also requires both sides to run the same commit, because a frozen
  `SIM_VERSION` cannot tell two development builds apart.

## At launch

- Netplay compares `PROTOCOL_VERSION` and `SIM_VERSION` without the commit.
- The recordings behind Home are refused by a new `SIM_VERSION`, and a change to
  the simulation's state can stop their checkpoints restoring. A shell test
  catches both; `aftermine-driver home-replays` records them again.
- A moved state-hash row requires a new `SIM_VERSION`, and the bless gate's
  refusal says so instead of offering the same-version override. The `stats#`
  rows move with any change to a unit or structure table or to `stats::RULES`.
- Each format version moves with its file's shape, except the settings format,
  which moves only when a saved value changes meaning. The package version moves
  with each release.
- The apps' `icloud-container-environment` entitlement moves from Development to
  Production, after the CloudKit schema is deployed to Production in the
  CloudKit Console. Records mirrored during development stay behind.
