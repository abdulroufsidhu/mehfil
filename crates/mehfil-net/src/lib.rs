//! Mehfil's networking: every way two nearby devices can reach each other,
//! used at once.
//!
//! * [`link`]: one physical path type (LAN over one network interface,
//!   loopback, and later BLE and Wi-Fi Direct).
//! * [`mesh`]: peers, discovery beacons, per-path ping and loss, and
//!   multipath sending with first-copy-wins de-duplication.
//! * [`lobby`]: host/join handshake that turns nearby peers into a session.
//! * [`ggrs_socket`]: plugs the mesh into the GGRS rollback library.
//!
//! Games never see any of this. The platform hands a game its inputs only.

pub mod ggrs_socket;
pub mod link;
pub mod lobby;
pub mod mesh;
mod packet;

use serde::{Deserialize, Serialize};

/// A device on the mesh. Random per run for now; a persistent keypair later.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PeerId(pub u64);

impl std::fmt::Debug for PeerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:08x}", (self.0 >> 32) as u32)
    }
}

impl std::fmt::Display for PeerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

/// Logical streams multiplexed over the mesh.
pub mod channel {
    pub const LOBBY: u8 = 0;
    pub const GGRS: u8 = 1;
    pub const COUNT: usize = 2;
}

/// A tiny non-cryptographic RNG for ids and simulated packet loss.
pub(crate) fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
    );
    h.write_u32(std::process::id());
    h.finish()
}
