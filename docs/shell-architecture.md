# Shell architecture

`aftermine-shell` presents a deterministic match through a native macroquad
window. It owns wall-clock pacing, input, screen flow, rendering, audio and
persistence. Shared replay and diagnostic services live in `aftermine-kit`, and
the live and headless debug surfaces share `aftermine-protocol`.

This document states the contracts the shell keeps. It does not describe every
control or animation; those live in the code and its tests. Crate entry points
are in the [shell README](../shell/README.md), and live-driving procedures are
in the [aftermine-live-qa skill](../.agents/skills/aftermine-live-qa/SKILL.md).

## Session ownership

`Game` owns one live session: its starting `Scenario`, authoritative `State`,
bot controllers, pending commands, replay and keyframe recorders, clock and
presentation state. `Clock` holds whether time runs, its speed and the tick debt
a frame carries; the live match and the replay viewer each own one.
`Presentation` holds the camera, selection, interpolation, effects and audio
cues. Rendering and read-only UI queries borrow a `Scene`: the active world,
scenario, pending commands, presentation and clock. Neither `Presentation` nor
`Scene` owns or advances a simulation.

`Game::do_tick` is the only local path that advances state. It collects staged
human and debug commands and bot commands, records them at the current tick,
calls `State::tick`, then updates statistics and presentation. Fast advancement
may skip intermediate presentation work but uses the same recorded path. A
networked session runs the host's batches through `Game::run_batch`, which
shares the record, tick and update steps; only the host runs bots.

The shell may use floats, frame time and interpolation to read input and present
a match. Only tick-stamped `PlayerCommand`s cross into the simulation. Camera,
audio, selection and presentation caches cannot change authoritative state.

Local input uses the first seat without a bot in scenario order, or seat zero
for an all-bot scene. A networked session binds an explicit seat instead. This
choice never changes the configured controllers.

Color means ownership only. The viewer's own seats wear a fixed color, allies a
blue family and each hostile team a family of its own, with seats ranked in seat
order, and every owner-colored element reads the same per-view table. No two
seats share a color. A viewer with an ally sees hostile families clear of the
ally blues; only a viewer with no ally to confuse sees a hostile team in blue.

Home plays a bundled recording behind its menu. That playback is presentation
only: it shares nothing with the player's match, makes no sound, holds still
under reduced motion and is unloaded while a match runs. A recording that will
not load leaves Home on its plain page.

`App` owns resources that outlive a screen: the live `Game`, configuration,
input funnel, New Match draft, assets, audio, debug channels and profiling. Each
`Screen` variant owns its local interaction state, and a screen opened over
another restores the one it displaced wholesale on leave. `app/screen.rs`
answers every per-screen question with one exhaustive match each.
`screen_flow::settle` runs on every change of screen, from any source, and runs
the old screen's exit step and the new one's enter step. Every new match,
however it starts, arrives through `App::install`. Screen update logic accepts
injected viewport and input state, so navigation is tested without a GPU window.
No test can build an `App`, so a frame function draws and applies what pure
steps decide: where a finished save or load goes, what a pause choice does and
how match setup's Start launches.

The New Match draft records each seat's difficulty and stance. Launch writes
distinct personality seeds into the `Scenario`; ordinary launches draw them from
wall-clock and process identity, and automation uses a fixed source. This is the
only point where the shell uses ambient entropy for a match. Restart, Rematch,
saves and replays keep the recorded setup.

### Bots

Live ticks and replay reconstruction run bots through
`aftermine_kit::bot_execution`. Due bots may think concurrently against the same
immutable state, and their commands join in seat order before they are recorded.
`State::tick` stays serial. After every tick, reconstruction included, `Game`
passes the report to `aftermine_kit::controller::record_events`.

Between ordinary live ticks, `Game` may compute one decision in the background
on cloned controllers and a shared `Arc<State>`. When it is consumed, world
identity, tick and seat order must match. A late decision is joined at its tick,
never skipped or replaced by a timeout. Saves read the pre-decision controllers,
prepared work is never saved, and replacing the session or world discards it.

### LAN matches

Match setup's LOCAL | LAN switch turns the setup screen into the host's lobby,
and `--host` opens it on a scenario file. `App` owns the match's `netplay::Link`
and pumps it once per loop pass on every screen that holds the match, so menus
sit over a running match. The host paces ticks at 1x, seals each tick's human
orders, appends bot commands and runs the published batch. Clients run batches
as they arrive. Only the host pauses, and speed is fixed.

When the session waits for a lost player, every machine shows the waiting
screen, and only the host can drop the seat or hand it to a bot. A replacement
bot starts with no memory and plays from its seat's own view. Its personality
seed comes from the world's hash and the seat and is recorded in the scenario,
so clients mirror it and saves capture it.

A client that loses its connection to an undecided match keeps its rejoin token
and tries to take its seat back for 30 seconds. The host snapshots the match,
and the client restores it as a new game that records from that tick. A rejoin
ticket in the data directory lets Home offer Rejoin later; it is deleted once
the seat can no longer be taken back. After a match is decided, the host closes
its connections only once every client has acknowledged the final batch, so late
hash reports are still checked.

A client saves only a watch-only recording. The host saves the undecided match
as a LAN checkpoint, by name and automatically. Loading one opens Match Setup
locked to the save, with a reserved seat for each joined player. A joiner
reclaims the seat its installation played, else the one played under its name;
an installation or name shared by two joiners identifies nobody.

### Lessons and match tips

A Basic Training lesson rides on its session as `Game::tutorial`. Each lesson is
a sandbox scene embedded from `shell/lessons/`, so it cannot be won or lost, and
its steps advance on what the world shows rather than on the commands that got
there. A session carrying a lesson is never saved. The first match after the
lessons is an ordinary session that its scenario name marks.

Match tips ride on the session as `Game::tips`, outside its save. A tip's rule
reads only the local seat's own forces, its current sight, remembered buildings,
the danger its Harvesters avoid and the HUD's attack alerts. No tip stages a
command.

## Frame and input flow

The frame loop:

1. Drains debug requests, deferring screenshot replies until rendering
   completes.
2. Polls the persistence worker and feeds the viewport to the camera.
3. Polls hardware input, appends injected input, and routes the events.
4. Pumps a running LAN link, which runs its match's ticks before any screen.
5. Updates and draws the active screen, which advances the live or playback
   clock unless paused or seeking, then settles any change of screen and
   delivers the frame's notices.
6. Captures requested screenshots, mixes audio, replies, paces the next frame
   and yields to presentation.

A transition that must show its destination at once reruns the loop inside the
same presented frame. A rerun reads no hardware input, so the key that opened a
screen never reaches it.

A frame's time is the display's where the platform reports it: on macOS, iOS and
tvOS, the time between the refreshes consecutive frames are shown on, so motion
steps evenly with what the display shows. Elsewhere, and across a gap no steady
display gives, it is the wall time between frames. Presentation (camera glides,
held pans, effects and music) reads frame time clamped to `MAX_PRESENTATION_DT`.
The live and replay clocks read unclamped time and cap their own catch-up, and a
negative or non-finite reading counts as no time. Two consecutive live frames of
`SUSPENSION_GAP_SECS` or more mean the app stopped presenting, as a suspended
iPad app or sleeping Mac does, and the match opens the pause menu instead of
catching up. Debug-server sessions are exempt.

Frames present on every `n`th refresh of the display, so they stay evenly spaced
and never tear. Before yielding, the loop asks `pacing` for `n` from the Frame
rate setting, the display's current refresh, whether the screen holds still and
whether the session runs uncapped, and tells the platform only when `n` changes.
The choices are the refresh divided by one to four, down to 30 frames a second,
and follow the refresh when it changes. The top choice is stored as Full, so it
follows the display, and a cap takes the fastest choice within it. A screen that
holds still (`Screen::still`) drops to the slowest choice once the player has
given no input for a second, never while a LAN link runs. The paced rate sizes
each frame's catch-up: the live and replay clocks run at most enough ticks for
64x at that rate, never fewer than 24, and a seek in flight takes half the
frame. The frame rate changes only how often the picture is drawn, never an
outcome.

`aftermine_protocol::RawEvent` is the common vocabulary for hardware and
injected input, so both take the same path. `input::apply_events` turns gameplay
events into camera and selection changes and staged commands. Cross-frame
gestures, held keys, touch state and control groups belong to the input layer.
Key bindings belong to the configuration alone; everything else borrows
`Config::bindings`. Controller buttons reach menus as the same canonical menu
keys through a fixed layout by position that no binding changes, text fields
included: the D-pad moves, the bottom and right face buttons confirm and go
back, the bumpers step tabs and the triggers page. The left stick presses the
arrows in menus only and never reaches a gameplay screen. The replay viewer and
final map read their own fixed pad layout by position. While a controller is in
use, pointer hover lights nothing and the cursor wears a heavier outline, so it
is the only highlight. Only a chord capture for a binding takes them raw: keys
alone bind, and a controller press cancels. `ActionResolver` pairs each release
with its original press, so modifier changes cannot strand a held action.
Keyboard card actions use the same availability checks as clicks. The debug
protocol's `SendCommand` stages an already-semantic command and does not
exercise UI mapping.

Coordinates are logical throughout input and layout; the hardware adapter
applies DPI conversion once. Touches arrive in the same ordered stream as mouse
events. A finger iOS takes away arrives as `TouchCancel` and completes no tap,
long-press, box or card press.

Game controllers have one adapter too. Each platform's pad API reports to `pad`,
which applies stick dead zones, sends a stick only when it moves, and releases a
pad's held buttons before it disconnects. Pad buttons are named by position, and
injected pad events skip the adapter. In a match, a reticle at the screen's
center is the controller's pointer. Every screen records the sticks, so a stick
let go under a menu cannot keep the camera moving, and hover and hit tests read
the reticle through the same `LayoutModel` as the mouse. A pad's presses act at
the reticle through the same selection, order, placement and targeting paths as
clicks. Menu opens the pause menu and View pauses, as the top bar's buttons do.
The buttons a pad holds drop with the rest of held input on every transition.

The Siri Remote is a pad of its own family on Apple TV, which the adapter maps
onto pad buttons and D-pad directions. Everything past the adapter treats it as
a pad, so menus need no second path. It can't play a match: while no controller
but the remote is connected, a local match holds, apart from the player's own
pause, so a controller connecting resumes only what the hold stopped; a LAN
match runs on for the other players. tvOS keeps controller presses from UIKit
until the shell offers them, which it does on Home, so Back leaves the app from
there and nowhere else, and never on the release of the Back that reached Home.

The replay viewer and final map give controllers one camera,
`camera::controls::RemoteCamera`, and nothing else reads the raw finger travel a
remote swipe reports.

A TV's system keyboard fills the screen, so it opens only when the player clicks
a field, and a form's cursor reaches its confirm button. The keyboard shows the
field's text, which the shell sends after each change, so the field's own rules
still decide what it holds. While it is up it has the controllers' presses, and
the game sees none of them, including a press that outlives it.

The controller's command ring (`radial`) is built from the panel model the
layout pass published, so a ring never offers what the panel would refuse, and a
pick presses the card itself, arming what its hotkey arms; X cancels one of what
a slice queues or else does what a right-click on its card does. A ring for a
selection of one kind never spills into More. Its build rings step the same
construction state the build keys do. The group ring is read from the control
groups and recalls and assigns through the same actions as the group keys. While
a ring is open it owns the pad's buttons and left stick, except the queueing
trigger, Menu and View; a button whose press it took, it also takes up, and a
stick still pushed when it closes moves the camera only once let go.

The controller's queue strip (`input::pad_dock`) lights one entry of the orders
dock as the layout pass published it, and A presses it through the same path as
a click on it. It holds the pad as a ring does, and while it is open the HUD
reads the lit entry as its hover. It closes once the dock has nothing to press,
the selection changes or another hand takes over.

The HUD lays out in a pure pass (`render::hud`) that measures text through a
supplied function, so it runs headless. Each frame lays it out before input,
again before each press or release that follows another event in the batch, and
before drawing. Hit testing and drawing consume the same `LayoutModel`, so a
click always hits what the next frame shows. The supported layout floor is iPad
mini in landscape, 1133×744 logical points at the default UI scale; smaller
windows are overflow stress cases.

A selection holds units of one allegiance or buildings of one owner, ordered by
id. A box, a two-finger box and a controller's paint sweep choose what they
select by one priority. Foreign entities can be inspected while visible, but
commands stay gated to the controlled seat, and the simulation makes the final
ownership, fog, cost, placement and target checks. Dead entities and hostiles
that leave sight drop out of the selection. Panels and tooltips read simulation
accessors. Static capabilities may show for foreign selections, but current
enemy orders, loads and income stay private. Placement and support previews use
authoritative queries rather than copying game rules, and an unknown concealed
mine cannot change any player-visible feedback.

Anything that spends or cancels resolves against the commands already staged:
grouped upgrades, grouped training, magazine orders, strike picks and queue
cancels. A purchase staged while paused therefore cannot be bought twice. Those
controls, the orders dock and the waypoint chain read the world with staged
commands applied through one cached `State::command_phase`, projected again only
when a tick or another staged command changes the batch. Grouped building
controls derive from capabilities rather than a list of building kinds. Grouped
upgrades spend available scrap in building id order. Grouped training queues one
unit at each selected producer; when scrap cannot pay for them all, the
producers with the least training time left in their queues get the units first,
then those with fewer units queued, then the lowest ids.

Ground orders name whole tiles clamped onto the map. Entity lookups keep the
unclamped tile, so a click in the camera's edge slack never binds to whatever
stands on the edge. The waypoint chain draws each walk at the tile the player
clicked rather than at the slot the simulation resolved, so it never reveals
unexplored ground.

One `PlacementVerdict`, cached per tick, staged-command count, selection and
candidate spot, feeds the ghost's tint, the mode ribbon and the click. Its
reachability check counts fogged and unexplored ground as open, so it never
reads what fog hides; the simulation's own path check still decides. A dragged
row of placements is judged again stamp by stamp against the exact pending phase
when it is staged.

Notices from outside a screen's controls go through `App::notify` and appear
where the player is looking. Toasts report refusals and outcomes, not modes the
ribbon already names.

### Platforms and hands

`platform::PLATFORM` is desktop on Windows, macOS and Linux, touch on iOS and TV
on tvOS. Platform facts branch on the constant and pure helpers take it, or the
fact they need, as a parameter, so every variant compiles and tests on every
platform. Only a desktop build offers Quit, reads its command line and opens
folders; elsewhere the player types through the system keyboard. On iPad and
Apple TV a match or replay playing keeps the screen on, as does an undecided LAN
match under its menus, since the system counts only touches as activity, and
every save and iCloud pass holds background time so leaving the app does not cut
it short. Only a touch build sizes controls for fingertips. Copy follows the
hands in use instead: each frame publishes the last pointer, whether a hardware
key has been pressed, and the controller pressed since the last key, click or
tap as `platform::Hands`; a mouse that only moves leaves a controller in use.
Lesson and tip cards follow the HUD instead. Outside pad mode, every screen
offers a pointer path for what Escape does.

Each platform's backend reports the refresh of the display the window is on and
presents on every `n`th refresh in the display's own timing, on whichever
display the window moves to. Where a platform reports no refresh, as Linux does
under gamescope, frames present at whatever rate it offers and the Frame rate
row shows its value without stepping. On Windows and Linux, where a driver
setting can override the interval, `pacing::Fallback` watches settled frame
times; once frames come faster than asked, the shell sleeps before presenting
each one for the rest of the session, holding even the full rate to the refresh,
timed to land on a refresh where the driver still waits for one. A change of
refresh starts the check over, and frames slower than asked never engage it. A
limiter outside the game, such as Steam's on Steam Deck, wins when it is slower;
the shell never works against it.

While a controller is in use, and always on a TV, the match HUD, the menus and
the replay viewer stand in pad mode: they leave out the controls a controller's
buttons stand in for, such as the drawn Back button, and name those buttons on
the controls that stay. Screens lay out as usual and pad mode only withholds
what it hides from hit testing and drawing, so nothing that stays moves. The
HUD's pad mode settles once a frame after the frame's input, so the press that
ends it is judged against the HUD the last frame drew.

Each finger records where it landed, and that decides what it may drive for its
whole life. `InputState::queue_held` merges Shift, the QUEUE toggle and a held
left trigger. Touch placement shows a ghost that builds only on its check mark;
the tap point is never the anchor. A finger's ghost and the reticle center a
footprint on the point they name, where the mouse names its corner, and the
preview and the press read the same anchor.

## Persistence and replay

`aftermine_kit::checkpoint::SessionCheckpoint` is the internal continuation
boundary: scenario, world, controller memory, pending commands and live
statistics at a completed tick. Capture borrows the host without draining inputs
or running bots. Restoration validates every piece before installing it and runs
no historical ticks. The session revision is independent of `SIM_VERSION`, and
restoration accepts only a matching revision. A checkpoint from another
simulation version, or one whose world today's checks refuse, first has its
world fitted to today's stats, then passes the same checks, and its command
history is dropped so the recording starts at the save. A fingerprint binds the
captured scenario and world together; it checks consistency, not authenticity,
is checked against the world as saved, and is recomputed once it is fitted. Each
bot seat must supply exactly one controller checkpoint. The shell adds the human
seat, concession statistics and decorative boundary exploration. Camera,
selection and effects rebuild, and the clock opens paused.

Player saves use `.amsave`: `AFTERSAV` magic, a little-endian 32-bit header
length, a JSON metadata header, and one checksummed Zstandard frame holding a
CBOR checkpoint. Headers are bounded to 64 KiB, and file size and decoded
payload to 256 MiB. The loader requires exact lengths and no trailing data,
checks revisions, and validates metadata against the restored session. There is
no format migration.

A save also carries the commands its recording holds since the scenario's start,
so a resumed match keeps recording onto its whole history. Loading checks their
shape. A background thread then replays them to the saved tick and compares the
world hash; a history that does not reproduce the saved world gives way to a
recording that starts at the saved world.

An `.amreplay` file has `AFTERREP` magic, a little-endian 32-bit header length,
a JSON header indexing its frames, one checksummed Zstandard frame holding the
compact JSON replay, and the keyframes in index order. A live match keeps the
world every 1,024 ticks, encoded off the frame thread. Keyframes are a cache
over the command log, never a second source of truth: each carries its tick and
world hash, and a restore checks the decoded world against both. The loader
bounds the header, the replay and each keyframe. Plain JSON recordings load
without keyframes.

Each match owns one autosave slot. Its autosave and its finished recording share
an id, so the finished recording replaces the autosave, and rotation keeps whole
matches. A local match's named save also removes its autosave, and a session
whose content a save or loaded file already holds writes no autosave, so
Continue resumes the newest autosave or local named save. A decided match writes
its recording as soon as it ends. A match this machine can resume autosaves
after each minute of play, counted in ticks over speed so slow frames still
count and an OS suspension does not, and when the window goes inactive. A failed
background save is retried, and the player hears of a run of failures once.
Saves use the chassis atomic-write path.

On iPad and Mac, saves, finished matches, autosaves and replays live in the
app's iCloud Drive folder when iCloud Drive is available, and on the device
otherwise; diagnostics and the LAN rejoin ticket always stay on the device. On
Apple TV every one of these files lives in the app's cache, which tvOS may clear
while the app is closed. The folder is looked up off the frame thread at launch
and whenever the app returns to the foreground, and only the worker resolves
where a record goes, so the frame thread never waits on iCloud. Writes, deletes
and loads in that folder run under file coordination. A catalog scan first
starts downloading files iCloud holds but the device does not, and the shelf
scans again while any are on their way. With iCloud on, the shelf still lists
records kept on the device.

Every record file also mirrors through CloudKit's private database, one record
per file named by its folder and file name, so Apple TV shares records with iPad
and Mac. iPad and Mac mirror their iCloud Drive folder and Apple TV its cache;
workspace and automation runs never mirror. Passes run on a thread of their own,
never the worker, so CloudKit's waits never hold up a save. Files arrive only
while Home or the shelf is open or a load is waiting for them, never during a
match. A load waits a bounded time for a full pass under way, so a match does
not resume from an older copy and then save over the newer one, and a quit waits
a bounded time for this device's pushes. A pass that changes local records makes
the shelf scan again. A pass CloudKit refuses keeps why until a later pass gets
through, and meanwhile Apple TV's shelf says so, since there CloudKit holds the
only lasting copy. While CloudKit asks passes to wait, no load or quit waits on
the mirror.

Each record has a version: how far its match has been played, in ticks, or, once
deleted, a delete record one tick past the save it deleted. The most ticks wins
on every device and CloudKit refuses anything behind what it holds, so devices
agree whatever order changes reach them in, and a device's clock decides only a
tie. At the same tick a file beats a delete record. Each device keeps a manifest
of what it last agreed with CloudKit beside its own records, to tell what
changed here. Named saves carry their save time in their file name, so two
devices never use one name for different saves.

Only a player deletes from CloudKit: in the game, or by answering Home. The
iCloud Drive folder is a copy iCloud fills in on its own schedule, so a device
cannot tell a file deleted there from one not back yet, and a synced file
missing from it changes nothing elsewhere. Home asks about a missing save or
replay, whether to delete it everywhere or bring it back, and a file that
arrives first needs no answer. An autosave or finished match, which the game
cleans up on its own, just stays gone from that device. On Apple TV a missing
file is simply fetched again, and a cleared cache takes the manifest with it, so
the TV downloads its records again. CloudKit lacking a record deletes nothing. A
pass cut short, or one with a record that failed to arrive, keeps its place and
fetches the same changes again; a fetch that has to start over counts every
local file as new, so anything CloudKit lost goes back up.

Settings that belong to the player, not the device, also travel through iCloud's
key-value store on iPad, Mac and Apple TV, one key per setting with the newest
change winning. Settings tied to one device's screen, touch or pointer hardware,
network or installation, the install id among them, never leave the device, and
the device's own copy of the settings stays complete without iCloud. That copy
is a file, except on Apple TV, where only user defaults last. Another device's
change applies at launch or on Home, never during a match, a lobby or the
Settings screen, so no synced setting reaches a running session.

One app-owned worker performs save encoding, save and checkpoint disk I/O,
restoration and catalog scans, one operation at a time. Jobs carry unique ids,
so a stale result cannot replace a newer session. Restoration produces CPU data,
and presentation installs only on the frame thread. A load can be cancelled
until the restored session is committed, and cancelling keeps the previous
session. A window close during a save waits for it and for the exit save. The
debug protocol refuses session mutations while a load or save owns the boundary.

A recording may start from a world checkpoint rather than tick zero. Its
commands cannot precede that origin, playback and statistics cover only the
available suffix, and such a recording cannot resume live play because it holds
no controller memory.

`Game::from_replay` rebuilds a session from recorded commands. Bots observe the
reconstruction to rebuild their memory, but their regenerated commands are
discarded; the recorded log is authoritative.

### Read-only playback

`aftermine_kit::playback::Playback` owns replay-viewer state: no bots, no
recorder and no new commands. A seek restores the latest stored world at or
before its target and replays the rest. Opening a replay starts a background
fill that re-simulates the record, keeps worlds to seek from, and checks every
stored keyframe's hash against the world the log produces; a mismatch drops the
recording's keyframes. Seeks are exact with or without the fill.

`PlaybackSession` owns the engine, its own `Clock` and its own `Presentation`,
while `App` keeps the live game hidden behind it. Authoritative mutations are
refused, and playback writes no recording.

Unfinished records resume rather than play back, so a fog-free viewer can never
scout a live match. Completed records can be watched. Developer `--watch` may
open any compatible replay.

## Performance and diagnostics

The player-facing Performance readout only observes completed frame
measurements. Off adds no timing samples. Debug-server, automation and
`--profile-frames` sessions run uncapped, presenting every frame the platform
offers whatever the Frame rate setting says, so harnesses and measurements see
the display's full rate.

Crash and freeze diagnostics are always on and write nothing while play is
healthy. The main thread publishes its stage and tick through atomics, each bot
seat marks its running decision, and a watchdog records stalls and recoveries.
The panic hook records the message, location, thread and backtrace. A fatal
error without a panic is logged before exit, since a packaged app has no
console. Incident logs are bounded and count what they drop.

Every tick of a live or LAN match runs behind one unwind boundary. A panic there
writes a crash dump: the commands through the last completed tick as a standard
replay, and a manifest written last. A match whose recording starts at a saved
world has no controller memory to rebuild, so its dump reproduces simulation
panics but not bot panics.

Report export runs off the frame thread. Reports stay local, and diagnostics
never take screenshots or enable the debug server. Diagnostics are observational
and never become replay input; failures reproduce from the recorded replay, not
from timing.

## Debug protocol

`aftermine-protocol` owns JSON-lines envelopes, bounded TCP framing, input
events and state views. The live server binds loopback. Socket threads parse
requests and pass them to the main thread; they never touch the game. Requests
execute between frames, with screenshot replies deferred until GPU readback.

`DebugSession` and `dispatch_shared` define the common state and clock surface
for live play, read-only playback and the windowless session. Window-only
capabilities are offered only where they are real, and unsupported requests are
refused explicitly. A LAN match refuses clock, speed, load and performance
requests, refuses pause and resume on clients, and accepts `SendCommand` only
for the machine's bound seat.

`StateView` is an omniscient QA view, not an exact serialized state; use
`State::hash` for identity. `FogView::capture` is the player-knowledge view for
players and agents, and bots read the equivalent `ObservationData`; a parity
test keeps the two in agreement. Player-facing commands and effects must respect
that knowledge boundary.

## Rendering and audio

A map's theme grades its terrain: floor, walls, pits, levels, rocks and
blockers. Grading is atmosphere only. Units, chrome and the minimap stay
ungraded, and no theme may carry information or crowd out seat colors.

The GPU renderer owns camera clipping, fog composition, sprites, effects and
screen chrome. Interpolation smooths fixed ticks without moving simulation
entities. A drawn ground body may trail its simulation position or lean off its
heading within small fixed bounds, while selection, targeting and aim read
simulation truth. Presentation derives from authoritative events and state, and
seeks reset interpolation and rebuild persistent effects. Pause and speed follow
each session's `Clock`.

Cosmetic visuals never reveal unseen events. Destruction and projectile caches
keep the identity and pose an event needs after its entity is gone. Cosmetic
contact points never change simulation targeting, damage or splash.

`assets` loads the generated sprite atlas, whose manifest covers every sprite
key the shell resolves. Frame counts come from the atlas, the animation code
owns timing, and tests keep every selected frame below the shipped count. `look`
declares each unit and defense kind's scale, gait, mechanisms, weapon report and
far-zoom marker in exhaustive matches, so a new kind must state each part. Facts
the simulation already states, such as which kinds fly, crash, scout or fight,
are read from its stats.

Terrain art derives from map geometry alone. `GroundLayout` is computed once per
match and kept, so revealed terrain never changes as fog lifts. Match setup
builds it off the main thread when it picks the map, so the first frame does
not. Peaks and pits that mirror each other under the map's half-turn step as
mirror images. A match's first frame records its terrain once, as geometry, and
a worker builds that into meshes over a small atlas. Every frame draws the
meshes under the camera's one transform, so a pan or zoom never redraws terrain
and no piece of it moves against another. Until the meshes are ready, the
terrain draws straight to the screen. Materials live as long as the sprites:
macroquad deletes a dropped material's pipeline at once, even under draws still
queued for the frame.

Entity sprites read every page through one material and draw with macroquad's
white texture, so neither a page change nor an untextured fill between sprites
ends a batch. Keep it that way: each macroquad draw call keeps a vertex buffer
for the life of the app.

Apple platforms draw with Metal and the others with OpenGL. Every custom
material carries both a Metal program and a GLSL pair that draw the same pixels,
and a render target reads back the same way up under either.

Map tiles show authoritative simulation fog. The replay viewer is fog-free, and
so is a seat out of an undecided match once no LAN teammate plays on whom it
could tip off. The off-map quarry margin's exploration is presentation-only and
is kept in player checkpoints.

`entity_lod` derives reduced-resolution entity textures at startup without
changing the atlas bytes. Startup decodes and uploads one atlas page at a time,
and `entity_lod` takes what it needs from each before the next is decoded, so
loading never holds two decoded pages at once. `strategic_markers` draws role
and allegiance cues at distant zoom from the same player knowledge as world
rendering, and never changes positions, selection or the simulation.

Own and allied missiles draw wherever they fly; a hostile missile draws only
while the viewer sees the tile under it. What a seat knows of a hostile warhead
from `State::known_warheads` draws above the fog regardless, and Lattice
launches follow `State::interception_forecast`.

Simulation events enqueue audio cues. `mixer::spec` is the one table of what the
shell decides per sound kind: clip, bus, mix weight, and whether it is a blast.
Blasts, building destruction and aircraft impacts are audible through fog
regardless of owner, at full gain inside the viewport and fading to silence a
fixed distance beyond it. One the viewer did not witness, and that neither they
nor an ally set off, plays set back. Every other positioned sound follows sight
and fades to silence beyond the viewport in proportion to its size, except the
seat's own notices, such as a unit ready, which play from where they happened
but never drop below a floor. Same-kind events coalesce to the loudest emitter,
and inaudible events use no voices. The score's cues follow the same knowledge:
a siege comes from hits on the seat's own structures, a final push only from its
units' hits on hostile structures it sees, and the fight's size, which brings up
the fight layer and a big battle, only from gunfire it hears, counting a gun it
cannot see by what it hits. Continuous sounds are owned and stopped individually
and rebuilt when presentation resumes. A clip's level is a loudness target that
the sound generator turns into its mixer gain. Settings volumes apply after each
bus's processing, and the master output never exceeds its ceiling. Audio never
feeds a simulation decision. Production sprite and sound bytes stay owned by
their generators and approval workflows.

The tiny-skia renderer in `aftermine-kit` produces whole-map CPU schematics. It
shares none of the native atlas, camera, HUD or animation. CPU goldens prove
deterministic schematic composition; presentation and input claims need the real
shell.

## Source and test map

| Contract                      | Primary source                                                                                         | Behavioral evidence                                                             |
| ----------------------------- | ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------- |
| App ownership and screen flow | `shell/src/app.rs`, `shell/src/app/screen_flow.rs`, `shell/src/screens/`                               | Screen-flow step tables, screen tests, `driver/tests/menu_ux.rs` (Linux CI)     |
| Live tick and recording       | `shell/src/game.rs`                                                                                    | Game tests, `driver/src/smoke.rs`                                               |
| Input and shared geometry     | `shell/src/input.rs`, `shell/src/layout.rs`, `shell/src/panel.rs`                                      | Input and layout tests, plus real-window drills in `driver/tests/pad_wiring.rs` |
| Saves                         | `shell/src/autosave.rs`, `shell/src/saves.rs`, `shell/src/app/persistence.rs`                          | Module tests, the persistence step table                                        |
| Diagnostic persistence        | `kit/src/diagnostics.rs`, `shell/src/diagnostic_report.rs`                                             | Module tests                                                                    |
| Playback and seeking          | `kit/src/playback.rs`, `shell/src/screens/playback.rs`                                                 | Playback tests                                                                  |
| Protocol capabilities and fog | `protocol/src/session.rs`, `protocol/src/view.rs`, `shell/src/debug_server.rs`                         | Protocol tests, `driver/tests/session_parity.rs`                                |
| Native presentation           | `shell/src/look.rs`, `shell/src/render.rs`, `shell/src/assets.rs`                                      | Asset and look tests                                                            |
| CPU schematics                | `kit/src/render.rs`                                                                                    | `driver/tests/golden.rs`                                                        |
| Audio                         | `shell/src/audio_engine.rs`, `shell/src/mixer.rs`, `shell/src/audio_mix.rs`, `shell/src/soundtrack.rs` | Module tests                                                                    |
| iPad, Apple TV and Mac apps   | `apple/`, `shell/src/platform.rs`                                                                      | iOS and tvOS clippy in CI, device builds                                        |
