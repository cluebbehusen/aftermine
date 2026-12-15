# Versioning

Aftermine releases through the App Store, as release candidates archived in
Xcode, and as desktop packages built from a release tag. Settings and player
saves carry over from every build. Replays and LAN play carry over while
`SIM_VERSION` holds.

| Version                           | Defined in                                                                                  | Gates                                                                                                                                                                                                                                                                                                                      |
| --------------------------------- | ------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Package version                   | `Cargo.toml`                                                                                | Nothing. Players see it, and the iOS and macOS bundles use it as their version string.                                                                                                                                                                                                                                     |
| Bundle build number               | `git rev-list --count HEAD`, stamped by `apple/build_rust.sh`                               | App Store Connect, which needs a higher build number for each upload, and on the Mac across every version. Only release candidates from the current release line are uploaded, in order, so the count keeps rising.                                                                                                        |
| Build commit                      | `build-support/identity.rs`                                                                 | LAN play between builds that are not both releases. Replays, player saves and diagnostic reports record it, marked dirty for local changes, as provenance only.                                                                                                                                                            |
| Release flag                      | `AFTERMINE_RELEASE=1` at build time, set by the Xcode archive step and the release workflow | LAN play: two release builds pair whenever their protocol and sim versions match, so a patch that leaves both alone still plays with the release before it.                                                                                                                                                                |
| `aftermine_sim::SIM_VERSION`      | `sim/src/lib.rs`                                                                            | Replays recorded by another sim are refused, and LAN play needs the same one. A player save from another sim loads with values over today's limits brought down to them. Hash fixtures carry it as a stamp.                                                                                                                |
| `aftermine_net::PROTOCOL_VERSION` | `net/src/lib.rs`                                                                            | LAN play.                                                                                                                                                                                                                                                                                                                  |
| Save format                       | `shell/src/saved_game.rs`                                                                   | `.amsave` files.                                                                                                                                                                                                                                                                                                           |
| Replay format                     | `kit/src/replay.rs`                                                                         | `.amreplay` files.                                                                                                                                                                                                                                                                                                         |
| Session checkpoint revision       | `kit/src/checkpoint.rs`                                                                     | Session checkpoints inside player saves. It moves only when a saved value changes meaning, since a save from another sim loads whenever it still reads and passes the checks.                                                                                                                                              |
| Settings format                   | `shell/src/config.rs`                                                                       | The settings file, where a mismatch falls back to defaults, and the names of the settings it keeps in iCloud, so another format never reads them. Within one format each setting loads on its own, and one the file lacks or cannot read takes its default, so adding, removing or retyping a setting needs no new format. |
| `OBSERVATION_VERSION`             | `sim/src/observation.rs`                                                                    | Nothing yet. It labels bot observations for consumers outside the game.                                                                                                                                                                                                                                                    |
| Driver report versions            | `driver/src/replay_inspect.rs`, `driver/src/replay_summary.rs`, `driver/src/bot_eval.rs`    | Nothing. They label JSON reports for scripts.                                                                                                                                                                                                                                                                              |

Each file type carries one format number, owned by the code that writes it.
Replays also check the sim version. LAN's `Hello` and beacon header keep their
shape from the first release on, so builds of different versions can still read
each other's and say why they cannot play together.

## Releases

- A release candidate sets the package version and moves each other version
  whose job changed since the last release tag, once. `tools/release_check.py`
  runs when Xcode archives and again on the release tag. It refuses uncommitted
  changes, and, when source under `sim/` or `chassis/` or the locked `fixed`
  version changed since the last tag, it asks for a higher `SIM_VERSION` or,
  after the last rule change, a commit with a line reading
  `sim-rules: unchanged`. A new `SIM_VERSION` refuses the recordings behind
  Home; `aftermine-driver home-replays` records them again.
- Before submitting, load saves from the previous release in the candidate,
  including one with bots.
- At submission, cut `release/<major>.<minor>`. Archive iPad, Mac and Apple TV,
  check each upload in TestFlight, then submit those builds. Fixes from review
  land on the release branch and merge back into `main`. A fix touching `sim/`
  or `chassis/` rebuilds every platform, so every copy of a release runs the
  same rules.
- When every platform is approved, tag `v<version>` at the newest approved
  commit. The package workflow builds the Windows and Linux release packages
  from the tag into a draft GitHub release, published once the App Store
  versions are live.
- There is one public release line: a fix after a release is the next patch
  version of the latest release, from its release branch.
- Release builds read Production CloudKit data and development builds read
  Development, since the entitlements leave the environment to the signing.

## Between releases

- Versions stay as the last release left them, and never add code that reads
  another build's files. Settings and player saves are the exceptions: each
  setting that still reads is kept, and a save from another sim loads once its
  world is fitted to today's stats.
- When a change moves a row of `driver/tests/goldens/state-hashes.json`,
  re-bless at the same version with
  `BLESS=1 BLESS_SAME_VERSION=1 cargo test -p aftermine-driver --locked` and
  name the moved rows and the reason in the PR. Opponent fixtures re-bless with
  `BLESS=1` alone. The hashes cover only staged scenarios, so the release check,
  not the fixtures, decides whether `SIM_VERSION` moves.
