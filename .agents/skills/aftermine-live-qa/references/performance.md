# Performance and persistence regression procedure

Use this procedure for changes to simulation hot paths, bot preparation or
scheduling, retained caches, checkpoint fields/encoding, or shell session
transitions. A local helper or documentation edit does not require the complete
matrix. Select the affected rows and state the scope before measuring.

## Portable regression checks

These run in the existing workspace test jobs; no wall-clock CI threshold is
needed. Run the focused checks while developing:

```sh
cargo test -p aftermine-kit --lib --locked bot_execution::background_tests::
cargo test -p aftermine-shell --locked saved_game::tests::
```

The size guards cover distinct failure modes:

- The existing 500-unit mass-battle generator, with both seats controlled, and
  the seven-bot Skyhook fixture scenario advance 24 ticks, then save through the
  production format. Each file must remain within 1 MiB compressed and 8 MiB
  decoded. Both resume for another 24 ticks with identical commands and worlds.
  These are short staged scale checks, not late-game performance measurements.
- The metadata test exercises the same reader used by file inspection and
  refuses any read or seek into the payload. A corrupt payload remains
  header-eligible but must fail full load.

These are generous ceilings, not exact serialization goldens. An intentional
increase needs a workload-specific explanation and measurements before changing
the ceiling. Do not relax deserialization safety bounds to satisfy a size test.
Existing shared-budget, production-reserve, pending-work, and background-seat
continuation tests remain required; do not replace them with whole-match hashes.

## Simulation hot spots

Simulation cost per tick, its benchmark workloads and exactness checks are in
the [simulation-performance skill](../../simulation-performance/SKILL.md). This
procedure covers native frames and persistence.

## Reproducible native workloads

Build once before timing, from the workspace root:

```sh
cargo build --release --locked -p aftermine-driver -p aftermine-shell
mkdir -p replays/performance
cargo run --release --locked -p aftermine-driver -- run fixtures/scenarios/skirmish.json --bots --ticks 720 --save-replay replays/performance/duel.json
cargo run --release --locked -p aftermine-driver -- run scenarios/compass-grand.json --bots --ticks 6480 --save-replay replays/performance/grand.json
cargo run --release --locked -p aftermine-driver -- run fixtures/scenarios/skyhook-anchorage.json --bots --ticks 6480 --save-replay replays/performance/skyhook.json
```

Use the authored scenarios and configured bot profiles. `--bots` retains one
passive local seat and the configured opponents; `--all-bots` is a different
workload. Preserve these generated inputs for the candidate/control comparison.
Do not independently regenerate both sides and assume their worlds are equal.
Record the source commit and any setup/profile changes beside the results.

```sh
cargo run --release --locked -p aftermine-driver -- profile-shell replays/performance/duel.json --from 240 --to 720 --speed 1
cargo run --release --locked -p aftermine-driver -- profile-shell replays/performance/grand.json --from 6000 --to 6480 --speed 1
cargo run --release --locked -p aftermine-driver -- profile-shell replays/performance/skyhook.json --from 6000 --to 6480 --speed 1
```

The profiler opens a 1280×800 window with disposable settings and data under
`target/aftermine-profile`, removed when the shell exits. It requires a
scenario-origin replay, reconstructs its prefix, then runs current controllers
live. It does not accept `.amsave` files or world-only replay origins. If the
match is already decided or leaves Playing during the window, choose and record
a comparable nonterminal interval; do not silently shorten the run. For
retention or late-game changes, additionally generate a longer record and
declare the matched late interval before comparing results. For scheduling
changes, repeat at 8× and 64× and report their throughput separately from
ordinary-speed frame headroom. Early dispatch has less time to help during
catch-up.

Run at least three isolated candidate/control trials without competing builds,
coverage or other benchmark jobs. Keep machine, resolution, DPI, camera,
profile, seed and interval fixed. Report absolute median and tail frame work,
frame intervals, over-budget counts, achieved tick rate, and unit/building
counts. Use 16.7 ms as the 60 FPS frame budget; do not gate shared runners on
that time. Investigate a repeatable regression above 10% with absolute costs and
variance. Controller throughput alone cannot establish a native frame
improvement.

## Where frame time goes

```sh
cargo run --release --locked -p aftermine-driver -- profile-graphics --trials 3 --out replays/graphics/before.json
cargo run --release --locked -p aftermine-driver -- profile-graphics --trials 3 --compare replays/graphics/before.json
```

Each workload draws one fixed sequence of frames, advancing 1/120 s per frame
whatever the display does, from replays kept in `replays/graphics`. Narrow a run
with `--only <name part>`. Compare runs on one machine only and run the same
binary twice first: a difference smaller than that repeat's is noise.

To measure what a scene state costs, such as a selection, pair a workload that
sets the scene up with one that doesn't and compare the two.
`mass-fogged-hold-12-selected` and `mass-fogged-hold-12` are such a pair. A
setup step injects the input events a player would make before the frame script
starts, and the workload runs in a shell of its own so nothing it changed
reaches the next one.

Check for other builds and shells before trusting a run. The Mac's frame
`interval` follows its display, so use `cpu` against the 8.33 ms budget, then
confirm a win on the iPad with the Detailed performance graph. A Mac with its
displays asleep runs unpaced and gives different numbers. The command holds them
awake and warns when frames still ran unpaced; a locked screen needs unlocking.

A quiet Mac runs a light frame several times slower than it can, and how much
slower wanders from run to run, so two spinning threads hold clocks up by
default. These numbers are for comparing changes and for how much work a frame
does. Use `--natural-clocks` to see what the OS chooses when left alone.

`--gpu` waits for the GPU after each frame and times the wait. That is
whole-frame only, because Apple GPUs render a pass tile by tile after it is
submitted. The wait has a floor even with every pass skipped, so measure that
before reading small differences. For one pass's GPU cost, compare two `--gpu`
runs, one with `--skip <pass>`. Draw calls and indices come from one captured
frame per workload on plain runs.

## Frame time on an iPad or Apple TV

The Apple TV is the slowest Apple device: an A15 drawing 4K through OpenGL ES,
which Apple translates to Metal. A cost the Mac hides, such as the graphics
driver's work behind each draw call, upload or render pass, can drop frames
there. Record the device itself with Instruments while the player plays.

1. Install the build under test with `cargo tv` or `cargo ipad`, and keep the
   Mac on the same commit for symbols.
2. Run `xcrun devicectl device info details --device <udid>` just before each
   recording. Until a tunnel is open, and again once the device idles or sleeps,
   `xctrace` lists it offline or stops at "Timed out waiting for device to
   boot".
3. Record with instruments named one by one, which records in Deferred mode and
   keeps the whole run. The Game Performance template records windowed and keeps
   only about the last 25 seconds of samples, GPU and display data, whatever
   `--window` says.

   ```sh
   xcrun xctrace record --device <udid> --instrument 'Time Profiler' \
     --instrument 'Metal Application' --instrument 'GPU' --instrument 'Display' \
     --instrument 'Hitches' --instrument 'Thermal State' --time-limit 8m \
     --output play.trace --launch -- dev.luebbehusen.aftermine
   ```

   `--launch` restarts the app, ending whatever the player has open: ask before
   starting. Attaching to the running app fails with "cannot find process". Stop
   early with `SIGINT`. Copying the recording off the device takes several times
   as long as the recording over Wi-Fi.

4. Export tables with
   `xcrun xctrace export --input play.trace --xpath '/trace-toc/run[@number="1"]/data/table[@schema="<schema>"]'`.
   `--toc` lists them. Rows refer back to earlier elements by `id` and `ref`;
   resolve those before reading values. `c++filt` demangles the Rust symbols in
   `time-profile` stacks.

Read the trace in this order:

- `displayed-surfaces-interval`: how long each frame stayed on screen. Anything
  past one refresh is a dropped frame, and its swap time anchors the rest.
- `time-profile`: main-thread samples around each long frame, against the steady
  cost of normal frames. A main thread that is idle through a long frame points
  away from the game's own work.
- `metal-gpu-intervals`: the game's GPU time per refresh.
- `hitches` and `hitches-renders`: when the system composites the game with many
  offscreen passes, a banner or other system interface is drawing over it, and
  the hitch belongs to the system.
- `device-thermal-state-intervals`: a hot device slows down on its own.

The Detailed performance graph on the device confirms a change without a
recording.

## Save/load and catalog transitions

Use the native shell for these measurements. The live protocol remains usable
for UI/status queries while a persistence operation owns the session.

For an isolated automated session, launch from a separate terminal. This changes
only the child process environment and prints the disposable profile location:

```sh
uv run - <<'PYTHON'
import os, pathlib, subprocess, tempfile
root = pathlib.Path.cwd()
qa = pathlib.Path(tempfile.mkdtemp(prefix="aftermine-performance-"))
env = dict(os.environ, HOME=str(qa / "home"), APPDATA=str(qa / "data"),
           XDG_DATA_HOME=str(qa / "data"), XDG_CONFIG_HOME=str(qa / "config"))
executable = root / "target" / "release" / ("Aftermine.exe" if os.name == "nt" else "Aftermine")
print(f"QA profile: {qa}", flush=True)
subprocess.run([str(executable), "--debug-server", "--profile-frames", "--paused",
                "--automation", "--window", "1280x800"], env=env, cwd=root, check=True)
PYTHON
```

In another terminal, use the same release driver:

```sh
driver() { cargo run --release --locked -q -p aftermine-driver -- "$@"; }
driver live load-replay replays/performance/skyhook.json
driver live ui
```

1. Launch an isolated QA profile with
   `--debug-server --profile-frames --paused --window 1280x800`. For unattended
   input add `--automation`; then use
   `driver live load-replay <scenario-origin replay>` to establish the scene. Do
   not combine automation startup with `--replay` or use real player save
   directories for benchmark duplication/deletion. Keep the QA profile until its
   reproductions and measurements are no longer needed.
2. Through Pause → Save game, produce an early and a representative late save.
   Record scenario, seed, profiles, tick, entity counts, file bytes, and the
   hardware/build identity. This uses the actual player-save encoder.
3. Bracket each UI operation with `driver live performance --reset`. Exercise
   named Save, shelf Load, Continue, a periodic autosave during live play, and
   entering a shelf containing sixteen copies of the same checkpoint under
   distinct filenames in the QA profile. Wait for the catalog to populate before
   choosing conditional rows. Inspect `driver live ui` instead of assuming a
   fixed menu index.
4. Separately record elapsed operation time and frame work. Named saves stay
   paused; a load presents its loading screen before dispatch and opens paused.
   Capture screenshots outside the timing window. Querying or loading through a
   debug request outside frame timing does not measure a UI transition stall.
5. Repeat cold-process operations and at least five warm cycles separately.
   Include saving immediately after loading, rather than warming away
   worker-admission delays. For worker/lifecycle changes, exercise cancel/retry
   and repeated replacements; check memory at comparable settled points and
   verify the previous session survives cancellation.

On the selected comparison machine, investigate warm 16-save discovery above 100
ms, capture/install p95 above 4 ms, any repeatable capture/install frame over
16.7 ms, and any repeatable save/load frame over 33.3 ms. A responsive loading
screen does not excuse a long total operation: report both. These are review
thresholds, not portable unit-test assertions. Cold spikes and unexplained
outliers remain in the report.

Keep generated replays and timing reports out of production commits. Retain
minimal reproducible inputs/generators and useful results; do not accumulate an
archive of every trial. The maintained scenarios, generators, tests and commands
above must remain sufficient to start again from a fresh checkout.
