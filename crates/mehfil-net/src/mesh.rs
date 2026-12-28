//! The mesh: who is nearby, every path to each of them, and multipath send.
//!
//! Each peer can be reachable over several paths (link + address). Every data
//! packet carries a per-peer sequence number. It goes out on the paths the
//! [`Policy`] picks, and the receiver keeps only the first copy. So the
//! effective latency is that of whichever path is fastest at that moment,
//! and losing one path costs nothing.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use web_time::Instant;

use serde::{Deserialize, Serialize};

use crate::link::{LinkKind, UdpLink};
use crate::packet::{self, Dedupe, Kind};
use crate::{PeerId, channel};

const BEACON_EVERY: Duration = Duration::from_millis(500);
const PING_EVERY: Duration = Duration::from_millis(200);
const PATH_TIMEOUT: Duration = Duration::from_secs(3);
const PEER_TIMEOUT: Duration = Duration::from_secs(6);

/// Which paths a data packet goes out on.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum Policy {
    /// Every live path, always. Lowest latency and most robust; costs
    /// bandwidth and, on phones, shared-radio airtime.
    #[default]
    All,
    /// Only the path with the lowest current latency.
    Best,
    /// The best path, plus every other live path while the best one looks
    /// unhealthy (silent, lossy, or jittery).
    Adaptive,
}

impl Policy {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "all paths",
            Self::Best => "best path",
            Self::Adaptive => "adaptive",
        }
    }
}

/// What a peer announces about itself.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Beacon {
    name: String,
    /// One address per link the peer has.
    endpoints: Vec<(u32, u16)>,
    /// Opaque advert set by the layer above (e.g. "hosting game X").
    advert: Vec<u8>,
}

/// One way to reach one peer.
#[derive(Clone, Debug)]
pub struct Path {
    pub link: usize,
    pub addr: SocketAddr,
    /// Smoothed round-trip time in ms; `None` until the first pong.
    pub rtt_ms: Option<f32>,
    pub jitter_ms: f32,
    pub pings_sent: u32,
    pub pongs: u32,
    /// Data packets received on this path.
    pub rx: u64,
    /// Data packets whose first copy arrived on this path.
    pub first: u64,
    pub tx: u64,
    pub last_rx: Instant,
}

impl Path {
    fn new(link: usize, addr: SocketAddr) -> Self {
        Self {
            link,
            addr,
            rtt_ms: None,
            jitter_ms: 0.0,
            pings_sent: 0,
            pongs: 0,
            rx: 0,
            first: 0,
            tx: 0,
            // Not heard from yet; becomes live on the first packet.
            last_rx: Instant::now() - PATH_TIMEOUT,
        }
    }

    pub fn alive(&self) -> bool {
        self.last_rx.elapsed() < PATH_TIMEOUT
    }

    /// Fraction of recent pings that got no answer.
    pub fn loss(&self) -> f32 {
        if self.pings_sent < 5 {
            0.0
        } else {
            1.0 - (self.pongs as f32 / self.pings_sent as f32).min(1.0)
        }
    }

    fn score(&self) -> f32 {
        let rtt = self.rtt_ms.unwrap_or(500.0);
        rtt + self.jitter_ms * 2.0 + self.loss() * 200.0
    }
}

pub struct Peer {
    pub id: PeerId,
    pub name: String,
    pub advert: Vec<u8>,
    pub paths: Vec<Path>,
    pub last_seen: Instant,
    pub duplicates: u64,
    seq_out: u32,
    dedupe: Dedupe,
}

impl Peer {
    fn new(id: PeerId) -> Self {
        Self {
            id,
            name: String::new(),
            advert: Vec::new(),
            paths: Vec::new(),
            last_seen: Instant::now(),
            duplicates: 0,
            seq_out: 0,
            dedupe: Dedupe::default(),
        }
    }

    fn path_mut(&mut self, link: usize, addr: SocketAddr) -> &mut Path {
        let i = match self
            .paths
            .iter()
            .position(|p| p.link == link && p.addr == addr)
        {
            Some(i) => i,
            None => {
                self.paths.push(Path::new(link, addr));
                self.paths.len() - 1
            }
        };
        &mut self.paths[i]
    }

    /// Best live path by latency, jitter and loss.
    pub fn best_path(&self) -> Option<usize> {
        self.paths
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive() && p.rtt_ms.is_some())
            .min_by(|a, b| a.1.score().total_cmp(&b.1.score()))
            .map(|(i, _)| i)
    }

    /// The lowest round-trip time over all live paths.
    pub fn rtt_ms(&self) -> Option<f32> {
        self.paths
            .iter()
            .filter(|p| p.alive())
            .filter_map(|p| p.rtt_ms)
            .min_by(f32::total_cmp)
    }
}

/// A handle to the mesh. Cheap to share: all state sits behind one lock, and
/// background threads do the receiving and the timed work:
///
/// * one receiver thread per link, blocked on its socket, so pings are
///   answered and data is queued the moment it arrives, whatever the game's
///   frame rate is doing;
/// * one thread for discovery beacons;
/// * one timer thread for beacons, pings, peer expiry and simulated delay.
///
/// Sends happen directly on the caller's thread, with no queueing.
pub struct Mesh {
    pub me: PeerId,
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<MeshState>,
    stop: AtomicBool,
}

/// Everything the mesh knows. Read it through [`Mesh::view`].
pub struct MeshState {
    pub me: PeerId,
    pub name: String,
    pub policy: Policy,
    links: Vec<UdpLink>,
    peers: HashMap<PeerId, Peer>,
    advert: Vec<u8>,
    inbox: [VecDeque<(PeerId, Vec<u8>)>; channel::COUNT],
    epoch: Instant,
    next_beacon: Instant,
    next_ping: Instant,
    scratch: Vec<u8>,
}

impl Mesh {
    pub fn new(name: &str) -> io::Result<Self> {
        let links = crate::link::open_ip_links();
        if links.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "no network links",
            ));
        }
        let discovery = match crate::link::open_discovery_socket(&links) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("mehfil-net: discovery disabled: {e}");
                None
            }
        };
        let receivers: Vec<(usize, UdpSocket, String)> = links
            .iter()
            .enumerate()
            .filter_map(|(i, l)| Some((i, l.receiver().ok()?, l.name.clone())))
            .collect();
        let me = PeerId(crate::random_u64());
        let now = Instant::now();
        let shared = Arc::new(Shared {
            state: Mutex::new(MeshState {
                me,
                name: name.to_owned(),
                policy: Policy::default(),
                links,
                peers: HashMap::new(),
                advert: Vec::new(),
                inbox: Default::default(),
                epoch: now,
                next_beacon: now,
                next_ping: now,
                scratch: Vec::with_capacity(packet::MAX_PACKET),
            }),
            stop: AtomicBool::new(false),
        });

        for (link, socket, name) in receivers {
            let shared = shared.clone();
            spawn(&format!("mehfil-rx-{name}"), move || {
                receive_loop(&shared, socket, Some(link))
            })?;
        }
        if let Some(socket) = discovery {
            let shared = shared.clone();
            spawn("mehfil-discovery", move || {
                receive_loop(&shared, socket, None)
            })?;
        }
        {
            let shared = shared.clone();
            spawn("mehfil-timer", move || timer_loop(&shared))?;
        }
        Ok(Self { me, shared })
    }

    /// Locks the mesh state for reading. Keep the guard short-lived, and do
    /// not call other `Mesh` methods while holding it.
    pub fn view(&self) -> MutexGuard<'_, MeshState> {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends `data` on `channel` to `to`, over the paths the policy picks.
    pub fn send(&self, to: PeerId, channel: u8, data: &[u8]) {
        self.view().send(to, channel, data);
    }

    /// Next message received on `channel`, if any.
    pub fn recv(&self, channel: u8) -> Option<(PeerId, Vec<u8>)> {
        self.view().inbox[channel as usize].pop_front()
    }

    /// Sets the advert included in this device's discovery beacons.
    pub fn set_advert(&self, advert: Vec<u8>) {
        let mut st = self.view();
        if st.advert != advert {
            st.advert = advert;
            // Announce changes right away.
            st.next_beacon = Instant::now();
        }
    }

    pub fn name(&self) -> String {
        self.view().name.clone()
    }

    pub fn set_name(&self, name: &str) {
        let mut st = self.view();
        st.name = name.to_owned();
        st.next_beacon = Instant::now();
    }

    pub fn set_policy(&self, policy: Policy) {
        self.view().policy = policy;
    }

    /// Display name of a peer, if it is known.
    pub fn peer_name(&self, id: PeerId) -> Option<String> {
        self.view().peers.get(&id).map(|p| p.name.clone())
    }
}

impl Drop for Mesh {
    fn drop(&mut self) {
        // Threads notice within one receive timeout and release the sockets.
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(f)
        .map(|_| ())
}

/// Blocks on one socket and handles each packet as it lands. `link` is
/// `None` for the discovery socket.
fn receive_loop(shared: &Shared, socket: UdpSocket, link: Option<usize>) {
    let mut buf = [0u8; 2048];
    while !shared.stop.load(Ordering::Relaxed) {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let at = Instant::now();
                let mut st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                match link {
                    Some(link) => st.handle(link, from, &buf[..n], at),
                    None => st.handle_discovery(from, &buf[..n]),
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            // e.g. ICMP port unreachable surfacing as ConnectionReset on Windows.
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn timer_loop(shared: &Shared) {
    while !shared.stop.load(Ordering::Relaxed) {
        let next = {
            let mut st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.run_timers(Instant::now())
        };
        let wait = next.saturating_duration_since(Instant::now());
        std::thread::sleep(wait.clamp(Duration::from_micros(500), Duration::from_millis(50)));
    }
}

impl MeshState {
    pub fn links(&self) -> &[UdpLink] {
        &self.links
    }

    pub fn peers(&self) -> impl Iterator<Item = &Peer> {
        self.peers.values()
    }

    pub fn peer(&self, id: PeerId) -> Option<&Peer> {
        self.peers.get(&id)
    }

    fn send(&mut self, to: PeerId, channel: u8, data: &[u8]) {
        let Some(peer) = self.peers.get_mut(&to) else {
            return;
        };
        peer.seq_out = peer.seq_out.wrapping_add(1);
        packet::encode(
            &mut self.scratch,
            Kind::Data,
            self.me,
            peer.seq_out,
            &[&[channel], data],
        );

        let best = peer.best_path();
        let healthy = best.is_some_and(|b| {
            let p = &peer.paths[b];
            p.last_rx.elapsed() < Duration::from_millis(150) && p.loss() < 0.05 && p.jitter_ms < 8.0
        });
        for (i, path) in peer.paths.iter_mut().enumerate() {
            // Paths not yet confirmed still get traffic: that is how they come alive.
            let use_it = match self.policy {
                Policy::All => true,
                Policy::Best => best.is_none_or(|b| b == i),
                Policy::Adaptive => best.is_none_or(|b| b == i) || !healthy,
            };
            if use_it && (path.alive() || path.rtt_ms.is_none()) {
                path.tx += 1;
                self.links[path.link].send(path.addr, &self.scratch);
            }
        }
    }

    /// Beacons, pings, expiry and simulated delay. Returns when to run next.
    fn run_timers(&mut self, now: Instant) -> Instant {
        if now >= self.next_beacon {
            self.next_beacon = now + BEACON_EVERY;
            self.send_beacons();
        }
        if now >= self.next_ping {
            self.next_ping = now + PING_EVERY;
            self.send_pings();
        }
        self.peers
            .retain(|_, p| p.last_seen.elapsed() < PEER_TIMEOUT);
        let mut next = self.next_beacon.min(self.next_ping);
        for link in &mut self.links {
            if let Some(due) = link.flush_delayed(now) {
                next = next.min(due);
            }
        }
        next
    }

    fn handle_discovery(&mut self, from: SocketAddr, data: &[u8]) {
        let Some((h, payload)) = packet::decode(data) else {
            return;
        };
        if h.kind != Kind::Beacon || h.sender == self.me {
            return;
        }
        if let Ok(beacon) = bincode::deserialize::<Beacon>(payload) {
            self.learn(h.sender, from.ip(), beacon);
        }
    }

    fn learn(&mut self, id: PeerId, from: IpAddr, beacon: Beacon) {
        let same_host = match from {
            IpAddr::V4(ip) => ip.is_loopback() || self.links.iter().any(|l| l.ip == ip),
            IpAddr::V6(_) => false,
        };
        let peer = self.peers.entry(id).or_insert_with(|| Peer::new(id));
        peer.name = beacon.name;
        peer.advert = beacon.advert;
        peer.last_seen = Instant::now();
        for (ip, port) in beacon.endpoints {
            let ip = Ipv4Addr::from(ip);
            if ip.is_loopback() && !same_host {
                // Their loopback is not our loopback.
                continue;
            }
            for (li, link) in self.links.iter().enumerate() {
                if link.reaches(ip) {
                    peer.path_mut(li, SocketAddr::from((ip, port)));
                }
            }
        }
    }

    fn handle(&mut self, link: usize, from: SocketAddr, data: &[u8], at: Instant) {
        let Some((h, payload)) = packet::decode(data) else {
            return;
        };
        if h.sender == self.me {
            return;
        }
        if h.kind == Kind::Beacon {
            // Beacons probed straight at our data socket (loopback discovery).
            if let Ok(beacon) = bincode::deserialize::<Beacon>(payload) {
                self.learn(h.sender, from.ip(), beacon);
            }
            return;
        }
        let now_us = at.duration_since(self.epoch).as_micros() as u64;
        let peer = self
            .peers
            .entry(h.sender)
            .or_insert_with(|| Peer::new(h.sender));
        peer.last_seen = at;
        let pi = {
            let path = peer.path_mut(link, from);
            path.last_rx = at;
            peer.paths
                .iter()
                .position(|p| p.link == link && p.addr == from)
                .unwrap_or(0)
        };
        match h.kind {
            Kind::Ping => {
                let mut buf = Vec::with_capacity(32);
                packet::encode(&mut buf, Kind::Pong, self.me, 0, &[payload]);
                self.links[link].send(from, &buf);
            }
            Kind::Pong => {
                let path = &mut peer.paths[pi];
                let Some(sent) = payload.get(..8).and_then(|b| b.try_into().ok()) else {
                    return;
                };
                let rtt = now_us.saturating_sub(u64::from_le_bytes(sent)) as f32 / 1000.0;
                path.pongs += 1;
                match path.rtt_ms {
                    None => path.rtt_ms = Some(rtt),
                    Some(prev) => {
                        path.jitter_ms += ((rtt - prev).abs() - path.jitter_ms) * 0.2;
                        path.rtt_ms = Some(prev + (rtt - prev) * 0.2);
                    }
                }
            }
            Kind::Data => {
                peer.paths[pi].rx += 1;
                if peer.dedupe.accept(h.seq) {
                    peer.paths[pi].first += 1;
                    if let Some((&ch, body)) = payload.split_first() {
                        if (ch as usize) < channel::COUNT {
                            self.inbox[ch as usize].push_back((h.sender, body.to_vec()));
                        }
                    }
                } else {
                    peer.duplicates += 1;
                }
            }
            Kind::Beacon => {}
        }
    }

    fn send_beacons(&mut self) {
        let beacon = Beacon {
            name: self.name.clone(),
            endpoints: self
                .links
                .iter()
                .map(|l| (u32::from(l.ip), l.local_addr().port()))
                .collect(),
            advert: self.advert.clone(),
        };
        let Ok(body) = bincode::serialize(&beacon) else {
            return;
        };
        let mut buf = Vec::new();
        packet::encode(&mut buf, Kind::Beacon, self.me, 0, &[&body]);
        for link in &mut self.links {
            link.send_beacon(&buf);
        }
    }

    fn send_pings(&mut self) {
        let now_us = self.epoch.elapsed().as_micros() as u64;
        let mut buf = Vec::with_capacity(32);
        packet::encode(&mut buf, Kind::Ping, self.me, 0, &[&now_us.to_le_bytes()]);
        for peer in self.peers.values_mut() {
            // Forget paths that went silent long ago, but keep probing recent ones.
            peer.paths
                .retain(|p| p.last_rx.elapsed() < PATH_TIMEOUT * 4 || p.pings_sent < 20);
            for path in &mut peer.paths {
                // Decay loss statistics so a recovered path recovers its score.
                if path.pings_sent >= 50 {
                    path.pings_sent /= 2;
                    path.pongs /= 2;
                }
                path.pings_sent += 1;
                self.links[path.link].send(path.addr, &buf);
            }
        }
    }

    /// Short human description of a link, for debug overlays.
    pub fn link_label(&self, link: usize) -> String {
        let l = &self.links[link];
        let kind = match l.kind {
            LinkKind::Loopback => "loopback",
            _ => l.kind.label(),
        };
        match l.impairment() {
            Some(i) => format!(
                "{} ({kind}, simulated {:.0}% loss +{}ms)",
                l.name,
                i.loss * 100.0,
                i.delay.as_millis()
            ),
            None => format!("{} ({kind})", l.name),
        }
    }
}
