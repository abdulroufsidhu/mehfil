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
rollback, on Linux. Next: Android, then iOS and web clients, then BLE.
