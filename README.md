# Mehfil

A platform for games played together by people in the same room, on
Android, iOS, web, Windows, macOS and Linux. Devices find each other and play
over every link they share at once (Wi-Fi/LAN today; Bluetooth LE and Wi-Fi
Direct next), keeping whichever copy of each packet arrives first.

Games are **extensions**: sandboxed WebAssembly modules with a manifest.
Mehfil itself ships without games. Its Get games page lists the published
catalog, downloads a game (checking every file's SHA-256) and installs it; the
first game is a top-down shooter.

## How it fits together

```
crates/mehfil-abi    the contract between platform and games (no_std)
crates/mehfil-net    links, discovery, multipath mesh, lobby, GGRS transport
crates/mehfil        the platform app (Bevy): launcher, lobby, rendering, rollback
extensions/shooter   the first game, compiled to wasm32
xtask                packaging: `cargo xtask dist|catalog|apk|web|ios`
```

* **Games are downloaded, not bundled.** `cargo xtask catalog` writes
  `dist/catalog/`: a `catalog.toml` listing each game with its files' sizes
  and SHA-256, and the files under `<id>/`. On every merge into `master`, CI
  publishes that folder as the only commit of the `extensions` branch, and
  the app reads it from
  `https://raw.githubusercontent.com/abdulroufsidhu/mehfil/extensions/catalog.toml`
  (set `MEHFIL_CATALOG`, when running or building, to use another). Games
  install into the app's data folder (`~/.local/share/mehfil/extensions` on
  Linux); in the browser they stay in memory for the visit.
* **Games only describe rules and shapes.** The platform owns the window,
  input, rendering, networking and rollback. Outlines are drawn by the
  platform from a role: blue for you, green for teammates, red for enemies.
* **Capabilities.** A game's `manifest.toml` lists what it needs. A game that
  doesn't declare `multiplayer` gets no networking at all: the platform
  doesn't start the mesh, and the `mehfil_mp` import module isn't linked, so
  the module fails to load if it tries to use it.
* **Deterministic rollback.** Only inputs (8 bytes per player per tick) cross
  the network. All simulation state lives in one memory region that the game
  reports; the platform snapshots it to roll back (GGRS) and hashes it to
  detect desyncs.
* **Multipath.** Every IPv4 interface is a separate link. Peers advertise an
  endpoint per link; every data packet goes out on every live path (policy
  `all`, or `adaptive` / `best`) and the receiver de-duplicates by sequence
  number. The F3 overlay shows each path's RTT, jitter, loss and how often it
  delivered first.
* **A launcher for the couch.** Library, game page, lobby, settings and a
  "Get games" page, sized for touch and fully usable with a gamepad (D-pad or
  left stick to move, A to select, B to go back) or the keyboard (arrow keys,
  Enter, Esc). Font: Inter (SIL OFL 1.1, `crates/mehfil/assets/fonts`).
* **Layouts by window size.** `SizeClass` picks *Regular* (desktop, tablets),
  *Compact* (short and wide: phones in landscape) or *Narrow* (portrait, thin
  windows) from the window's size in points. In Regular and Compact the home
  screen fits the window exactly: the games row is sized first and the hero
  panel takes what is left, dropping its tags and then its description when
  space runs out. Narrow is one column whose hero is at most half the screen.
  On touch screens every control is at least 40 dp tall.
* **High scores, kept by the platform.** A game may export `mehfil_result`
  (see `mehfil-abi`); modes with `scores = true` in the manifest get a
  per-device table (per mode and setting) shown on the mode card and at the
  end of a match, saved in the data folder or the browser's local storage.
  Games need no storage of their own and stay deterministic.
* **Small builds.** Only the Bevy parts Mehfil uses are compiled (window,
  input, gamepads, 2D meshes; the menus are egui), egui's own fonts are left
  out, and release builds optimise for size with whole-program LTO while the
  hot paths (game interpreter, simulation, rollback, networking, ECS, maths)
  stay optimised for speed. The Android APK is about 10 MiB.
* **Games declare actions; the platform binds devices.** A manifest lists
  `[[actions]]`, each a `stick` (the input's move stick), an `aim` (the aim
  offset) or a `button` (one of 16 bits), with optional default `keys` and
  `pad` controls. Games without actions get the original layout (move, aim,
  fire, four skills). A binding comes from the player's choice for that game
  (pause menu: Esc, Start or Back, then Controls), else their global choice
  for the slot (Settings), else the game's default, else the platform's.
  Taking a control another action uses swaps the two. Bindings are saved in
  `controls.toml` in the data folder (local storage on the web). Esc, Back,
  F3 and the gamepad's Start are kept for the platform.
* **Networking runs on its own threads.** One receiver per link blocks on its
  socket, so pings are answered and inputs are queued the instant they land,
  independent of the frame rate; a timer thread sends beacons and pings.

## Build and run

Needs Rust (pinned in `rust-toolchain.toml`, with the `wasm32-unknown-unknown`
target).

```sh
cargo run --release       # the platform; install games from Get games
```

To play the games in this checkout instead of the published ones:

```sh
cargo xtask dist          # build games into dist/extensions/
MEHFIL_EXTENSIONS=dist/extensions cargo run --release
```

Debug builds (`cargo run`) find `dist/extensions` by themselves.

### Two players on one machine

```sh
export MEHFIL_EXTENSIONS=dist/extensions
cargo run --release -- --name Host --host 2 &
cargo run --release -- --name Guest --join
```

### Android

Needs the Android SDK (`ANDROID_HOME`, default `~/Android/Sdk`) with an NDK,
build-tools and a platform installed, plus a JDK for signing.

```sh
cargo xtask apk           # -> dist/mehfil-<version>-arm64-v8a.apk
adb install -r dist/mehfil-*-arm64-v8a.apk
```

The APK is a NativeActivity (no Java/Gradle) and holds no games; they
download from Get games. The first run creates a release signing key at
`~/.android/mehfil-release.jks` (password in `mehfil-release.password`); back
both up, because Android only accepts updates signed with the same key. Set
`MEHFIL_KEYSTORE` and `MEHFIL_KEYSTORE_PASS` to use your own key instead.

Touch controls: drag on the left half to move, on the right half to aim and
fire, and tap the skill buttons around DASH. Aimed skills (an action with
`cast = "point"` or `"direction"` and a `range`) work like a MOBA's: drag
from the button to aim, let go to cast, or drag onto Cancel; a tap casts at
once. Settings and the in-match Controls page set cast mode (drag to aim or
quick cast), button size and opacity, left-handed layout and fixed sticks,
and "Move buttons" drags and resizes each game's buttons. Menu and Network
buttons sit at the top left; the Back button opens the menu in a match and
leaves a lobby. The app holds a Wi-Fi
multicast lock, because Android otherwise drops the beacons nearby devices use
to find each other.

winit cannot rebuild its event loop in a running process, so when Android
finishes the activity (rather than just backgrounding it) the app ends its
process, and the next launch starts fresh.

### Web

```sh
cargo install wasm-bindgen-cli --version <the version in Cargo.lock> --locked
cargo xtask web           # -> dist/web/
python3 -m http.server -d dist/web 8080   # then open http://localhost:8080
```

Browsers have no raw UDP, so the web version plays solo for now; web players
will join nearby games over WebRTC later.

### iOS

`cargo xtask ios` (macOS with Xcode) builds an unsigned
`dist/mehfil-<version>-ios-unsigned.ipa`. An iPhone only runs it once it is
signed, with an Apple developer account or a sideloading tool. Finding games
by multicast on iOS also needs Apple's multicast networking entitlement.

### Continuous integration

`.github/workflows/build.yml` builds Linux, Windows, macOS, Android, web and
iOS for every pull request into `master` (all must pass before merging) and
again after each merge, when the builds are kept as downloadable artifacts on
the workflow run and the games are published to the `extensions` branch. `master` only changes through pull requests.

### Firewall

Mehfil uses UDP ports 47777 (discovery) and 47778–47800 (game traffic).
Instances on one machine work without changes. To play with other devices
from a Linux machine running ufw:

```sh
sudo ufw allow 47777:47800/udp
```

### Simulating a bad link

```sh
MEHFIL_IMPAIR='wlp61s0:loss=30,delay=20,jitter=10' cargo run --release -- --log-net …
```

### Determinism check

`--synctest` plays solo while rolling back and re-simulating every frame,
failing if any re-simulation differs. `cargo test --release -p mehfil` runs the
same check headless.

## Status

Phase 1 (this): platform core, extension loader with capabilities, the
shooter (horde, team deathmatch, swarm stress test), LAN multipath with
rollback, on Linux and Android (arm64); Windows, macOS, web (solo) and
unsigned iOS builds in CI. Next: web players joining over WebRTC, testing on
iPhone, then BLE.
