//! Lets GGRS send its messages over the mesh, addressed by [`PeerId`].

use std::sync::Arc;

use ggrs::{Message, NonBlockingSocket};

use crate::mesh::Mesh;
use crate::{PeerId, channel};

pub struct MeshSocket {
    mesh: Arc<Mesh>,
}

impl MeshSocket {
    pub fn new(mesh: Arc<Mesh>) -> Self {
        Self { mesh }
    }
}

impl NonBlockingSocket<PeerId> for MeshSocket {
    fn send_to(&mut self, msg: &Message, addr: &PeerId) {
        if let Ok(bytes) = bincode::serialize(msg) {
            self.mesh.send(*addr, channel::GGRS, &bytes);
        }
    }

    /// Everything the receiver threads queued since the last call.
    fn receive_all_messages(&mut self) -> Vec<(PeerId, Message)> {
        let mut out = Vec::new();
        while let Some((from, bytes)) = self.mesh.recv(channel::GGRS) {
            if let Ok(msg) = bincode::deserialize(&bytes) {
                out.push((from, msg));
            }
        }
        out
    }
}
