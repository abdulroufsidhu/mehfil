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
use std::time::{Duration, Instant};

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

pub struct Mesh {
    pub me: PeerId,
    pub name: String,
    pub policy: Policy,
    links: Vec<UdpLink>,
    discovery: Option<UdpSocket>,
    peers: HashMap<PeerId, Peer>,
    advert: Vec<u8>,
    inbox: [VecDeque<(PeerId, Vec<u8>)>; channel::COUNT],
    epoch: Instant,
    next_beacon: Instant,
    next_ping: Instant,
    scratch: Vec<u8>,
    rx: Vec<(SocketAddr, Vec<u8>)>,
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
        let now = Instant::now();
        Ok(Self {
            me: PeerId(crate::random_u64()),
            name: name.to_owned(),
            policy: Policy::default(),
            links,
            discovery,
            peers: HashMap::new(),
            advert: Vec::new(),
            inbox: Default::default(),
            epoch: now,
            next_beacon: now,
            next_ping: now,
            scratch: Vec::with_capacity(packet::MAX_PACKET),
            rx: Vec::new(),
        })
    }

    pub fn links(&self) -> &[UdpLink] {
        &self.links
    }

    pub fn peers(&self) -> impl Iterator<Item = &Peer> {
        self.peers.values()
    }

    pub fn peer(&self, id: PeerId) -> Option<&Peer> {
        self.peers.get(&id)
    }

    /// Sets the advert included in this device's discovery beacons.
    pub fn set_advert(&mut self, advert: Vec<u8>) {
        if self.advert != advert {
            self.advert = advert;
            // Announce changes right away.
            self.next_beacon = Instant::now();
        }
    }

    fn micros(&self) -> u64 {
        self.epoch.elapsed().as_micros() as u64
    }

    /// Sends `data` on `channel` to `to`, over the paths the policy picks.
    pub fn send(&mut self, to: PeerId, channel: u8, data: &[u8]) {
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

    /// Next message received on `channel`, if any. Call [`Mesh::poll`] first.
    pub fn recv(&mut self, channel: u8) -> Option<(PeerId, Vec<u8>)> {
        self.inbox[channel as usize].pop_front()
    }

    /// Reads every socket and runs timers. Call at least once per frame.
    pub fn poll(&mut self) {
        let now = Instant::now();
        self.read_discovery();
        for link in 0..self.links.len() {
            let mut rx = std::mem::take(&mut self.rx);
            self.links[link].recv(&mut rx);
            for (from, data) in rx.drain(..) {
                self.handle(link, from, &data);
            }
            self.rx = rx;
        }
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
    }

    fn read_discovery(&mut self) {
        let Some(sock) = &self.discovery else { return };
        let mut buf = [0u8; 2048];
        let mut got = Vec::new();
        loop {
            match sock.recv_from(&mut buf) {
                Ok((n, from)) => got.push((from, buf[..n].to_vec())),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        for (from, data) in got {
            let Some((h, payload)) = packet::decode(&data) else {
                continue;
            };
            if h.kind != Kind::Beacon || h.sender == self.me {
                continue;
            }
            let Ok(beacon) = bincode::deserialize::<Beacon>(payload) else {
                continue;
            };
            self.learn(h.sender, from.ip(), beacon);
        }
    }

    /// Adds every endpoint in a beacon that one of our links can reach.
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

    fn handle(&mut self, link: usize, from: SocketAddr, data: &[u8]) {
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
        let now_us = self.micros();
        let peer = self
            .peers
            .entry(h.sender)
            .or_insert_with(|| Peer::new(h.sender));
        peer.last_seen = Instant::now();
        let pi = {
            let path = peer.path_mut(link, from);
            path.last_rx = Instant::now();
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
        let now_us = self.micros();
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
