//! Links: the physical ways to reach a peer.
//!
//! Each link is one radio or wire, e.g. "Wi-Fi interface wlan0" or "BLE".
//! The mesh sends every packet over every useful link and keeps the copy that
//! arrives first. Only IP links exist so far; BLE and Wi-Fi Direct plug into
//! the same trait.

use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::Duration;
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use socket2::{Domain, Protocol, Socket, Type};

/// Multicast group and port that discovery beacons go to.
pub const DISCOVERY_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 77);
pub const DISCOVERY_PORT: u16 = 47_777;
/// Data sockets use the first free port in this range, so a firewall needs
/// exactly one rule (`47777:47800/udp`), and instances on one machine can
/// find each other over loopback by probing the range.
pub const DATA_PORTS: std::ops::RangeInclusive<u16> = 47_778..=47_800;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum LinkKind {
    /// Same machine (development and multi-instance testing).
    Loopback,
    /// An IP network: Wi-Fi, Ethernet, a phone hotspot.
    Lan,
    /// Bluetooth Low Energy (planned).
    Ble,
    /// Wi-Fi Direct / device-to-device Wi-Fi (planned).
    WifiDirect,
}

impl LinkKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::Lan => "lan",
            Self::Ble => "ble",
            Self::WifiDirect => "wifi-direct",
        }
    }
}

/// Artificial impairment for testing multipath, set with `MEHFIL_IMPAIR`:
/// `wlp61s0:loss=30,delay=40;lo:loss=50` (loss in percent, delay in ms).
#[derive(Clone, Copy, Default, Debug)]
pub struct Impair {
    pub loss: f32,
    pub delay: Duration,
    pub jitter: Duration,
}

impl Impair {
    pub fn from_env(link_name: &str) -> Option<Self> {
        let spec = std::env::var("MEHFIL_IMPAIR").ok()?;
        for entry in spec.split(';') {
            let (name, opts) = entry.split_once(':')?;
            if name.trim() != link_name {
                continue;
            }
            let mut imp = Impair::default();
            for kv in opts.split(',') {
                let Some((k, v)) = kv.split_once('=') else {
                    continue;
                };
                let v: f32 = v.trim().parse().unwrap_or(0.0);
                match k.trim() {
                    "loss" => imp.loss = (v / 100.0).clamp(0.0, 1.0),
                    "delay" => imp.delay = Duration::from_micros((v * 1000.0) as u64),
                    "jitter" => imp.jitter = Duration::from_micros((v * 1000.0) as u64),
                    _ => {}
                }
            }
            return Some(imp);
        }
        None
    }
}

/// A UDP socket bound to one local interface address.
pub struct UdpLink {
    pub name: String,
    pub kind: LinkKind,
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
    socket: UdpSocket,
    local: SocketAddr,
    impair: Option<Impair>,
    delayed: VecDeque<(Instant, SocketAddr, Vec<u8>)>,
    rng: u64,
}

/// How long a receiver thread blocks before re-checking whether to stop.
pub const RECV_TIMEOUT: Duration = Duration::from_millis(100);

impl UdpLink {
    #[cfg(target_arch = "wasm32")]
    pub fn bind(_: &str, _: LinkKind, _: Ipv4Addr, _: Ipv4Addr) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn bind(name: &str, kind: LinkKind, ip: Ipv4Addr, netmask: Ipv4Addr) -> io::Result<Self> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        // Blocking with a timeout: a dedicated thread waits on each link, so a
        // packet is handled the moment it arrives rather than once per frame.
        socket.set_read_timeout(Some(RECV_TIMEOUT))?;
        let bound = DATA_PORTS
            .clone()
            .any(|port| socket.bind(&SocketAddrV4::new(ip, port).into()).is_ok());
        if !bound {
            socket.bind(&SocketAddrV4::new(ip, 0).into())?;
        }
        if kind != LinkKind::Loopback {
            socket.set_multicast_if_v4(&ip)?;
            socket.set_multicast_loop_v4(true)?;
            socket.set_multicast_ttl_v4(1)?;
        }
        let socket: UdpSocket = socket.into();
        let local = socket.local_addr()?;
        Ok(Self {
            name: name.to_owned(),
            kind,
            ip,
            netmask,
            socket,
            local,
            impair: Impair::from_env(name),
            delayed: VecDeque::new(),
            rng: crate::random_u64() | 1,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    pub fn impairment(&self) -> Option<Impair> {
        self.impair
    }

    /// Whether `ip` is directly reachable through this link.
    pub fn reaches(&self, ip: Ipv4Addr) -> bool {
        match self.kind {
            LinkKind::Loopback => ip.is_loopback(),
            _ => {
                let m = u32::from(self.netmask);
                (u32::from(ip) & m) == (u32::from(self.ip) & m)
            }
        }
    }

    fn next_rand(&mut self) -> f32 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545F4914F6CDD1D) >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn send(&mut self, to: SocketAddr, data: &[u8]) {
        if let Some(imp) = self.impair {
            if self.next_rand() < imp.loss {
                return;
            }
            if !imp.delay.is_zero() || !imp.jitter.is_zero() {
                let jitter = imp.jitter.mul_f32(self.next_rand());
                let at = Instant::now() + imp.delay + jitter;
                self.delayed.push_back((at, to, data.to_vec()));
                return;
            }
        }
        // Errors (no route, buffer full) are the same as a lost packet.
        let _ = self.socket.send_to(data, to);
    }

    /// Sends a discovery beacon out of this interface. On loopback there is
    /// no multicast, so every port of the data range is probed directly.
    pub fn send_beacon(&mut self, data: &[u8]) {
        if self.kind == LinkKind::Loopback {
            let own = self.local.port();
            for port in DATA_PORTS.filter(|p| *p != own) {
                let _ = self.socket.send_to(data, SocketAddrV4::new(self.ip, port));
            }
            return;
        }
        let _ = self
            .socket
            .send_to(data, SocketAddrV4::new(DISCOVERY_GROUP, DISCOVERY_PORT));
    }

    /// A second handle to the socket, for the thread that receives on it.
    pub fn receiver(&self) -> io::Result<UdpSocket> {
        self.socket.try_clone()
    }

    /// Sends simulated-delay packets that are due; returns when the next one is.
    pub fn flush_delayed(&mut self, now: Instant) -> Option<Instant> {
        while self.delayed.front().is_some_and(|(at, _, _)| *at <= now) {
            let (_, to, data) = self.delayed.pop_front().unwrap();
            let _ = self.socket.send_to(&data, to);
        }
        self.delayed.front().map(|(at, _, _)| *at)
    }
}

/// Browsers have no raw UDP: the web build gets no IP links. (Web players
/// will join over WebRTC instead.)
#[cfg(target_arch = "wasm32")]
pub fn open_ip_links() -> Vec<UdpLink> {
    Vec::new()
}

/// Opens one link per usable IPv4 interface, plus loopback.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_ip_links() -> Vec<UdpLink> {
    let mut links = Vec::new();
    let ifaces = if_addrs::get_if_addrs().unwrap_or_default();
    for iface in ifaces {
        let if_addrs::IfAddr::V4(v4) = &iface.addr else {
            continue;
        };
        let kind = if v4.ip.is_loopback() {
            LinkKind::Loopback
        } else if v4.ip.is_link_local() {
            // 169.254/16 usually means "no DHCP"; still a valid direct path.
            LinkKind::Lan
        } else {
            LinkKind::Lan
        };
        if kind != LinkKind::Loopback && !iface.is_oper_up() {
            continue;
        }
        if links.iter().any(|l: &UdpLink| l.ip == v4.ip) {
            continue;
        }
        match UdpLink::bind(&iface.name, kind, v4.ip, v4.netmask) {
            Ok(link) => links.push(link),
            Err(e) => eprintln!("mehfil-net: skipping {} ({}): {e}", iface.name, v4.ip),
        }
    }
    links
}

#[cfg(target_arch = "wasm32")]
pub fn open_discovery_socket(_: &[UdpLink]) -> io::Result<UdpSocket> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The socket that hears discovery beacons on every interface.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_discovery_socket(links: &[UdpLink]) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
    socket.set_reuse_port(true)?;
    socket.set_read_timeout(Some(RECV_TIMEOUT))?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT).into())?;
    let mut joined = false;
    for link in links.iter().filter(|l| l.kind != LinkKind::Loopback) {
        joined |= socket.join_multicast_v4(&DISCOVERY_GROUP, &link.ip).is_ok();
    }
    if !joined {
        // No LAN at all: still join on the default interface so that several
        // instances on one machine can find each other.
        let _ = socket.join_multicast_v4(&DISCOVERY_GROUP, &Ipv4Addr::UNSPECIFIED);
    }
    Ok(socket.into())
}
