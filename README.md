# Mehfil

A platform for games played together by people in the same room, on
Android, iOS, web, Windows, macOS and Linux. Devices find each other and play
over every link they share at once (Wi-Fi/LAN today; Bluetooth LE and Wi-Fi
Direct next), keeping whichever copy of each packet arrives first.

Games are **extensions**: sandboxed WebAssembly modules with a manifest. The
first game, a top-down shooter, is simply the extension that ships
pre-installed.

## How it fits together

```
crates/mehfil-abi    the contract between platform and games (no_std)
crates/mehfil-net    links, discovery, multipath mesh, lobby, GGRS transport
crates/mehfil        the platform app (Bevy): library, lobby, rendering, rollback
extensions/shooter   the first game, compiled to wasm32
xtask                packaging: `cargo xtask dist`
```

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
* **Networking runs on its own threads.** One receiver per link blocks on its
  socket, so pings are answered and inputs are queued the instant they land,
  independent of the frame rate; a timer thread sends beacons and pings.

## Build and run

Needs Rust (pinned in `rust-toolchain.toml`, with the `wasm32-unknown-unknown`
target).

```sh
cargo xtask dist          # build games into dist/extensions/
cargo run --release       # the platform
```

### Two players on one machine

```sh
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

The APK is a NativeActivity (no Java/Gradle). The shooter is compiled into it,
so it's pre-installed. The first run creates a release signing key at
`~/.android/mehfil-release.jks` (password in `mehfil-release.password`); back
both up, because Android only accepts updates signed with the same key. Set
`MEHFIL_KEYSTORE` and `MEHFIL_KEYSTORE_PASS` to use your own key instead.

Touch controls: drag on the left half to move, on the right half to aim and
fire, and hold the DASH button to dash. Leave and Network buttons sit at the
top left; the Back button also leaves a match or lobby. The app holds a Wi-Fi
multicast lock, because Android otherwise drops the beacons nearby devices use
to find each other.

winit cannot rebuild its event loop in a running process, so when Android
finishes the activity (rather than just backgrounding it) the app ends its
process, and the next launch starts fresh.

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
rollback, on Linux and Android (arm64). Next: iOS and web clients, then BLE.
