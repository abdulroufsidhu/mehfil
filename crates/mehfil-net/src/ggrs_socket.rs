//! Lets GGRS send its messages over the mesh, addressed by [`PeerId`].

use std::cell::RefCell;
use std::rc::Rc;

use ggrs::{Message, NonBlockingSocket};

use crate::mesh::Mesh;
use crate::{PeerId, channel};

pub struct MeshSocket {
    mesh: Rc<RefCell<Mesh>>,
}

impl MeshSocket {
    pub fn new(mesh: Rc<RefCell<Mesh>>) -> Self {
        Self { mesh }
    }
}

impl NonBlockingSocket<PeerId> for MeshSocket {
    fn send_to(&mut self, msg: &Message, addr: &PeerId) {
        if let Ok(bytes) = bincode::serialize(msg) {
            self.mesh.borrow_mut().send(*addr, channel::GGRS, &bytes);
        }
    }

    fn receive_all_messages(&mut self) -> Vec<(PeerId, Message)> {
        let mut mesh = self.mesh.borrow_mut();
        mesh.poll();
        let mut out = Vec::new();
        while let Some((from, bytes)) = mesh.recv(channel::GGRS) {
            if let Ok(msg) = bincode::deserialize(&bytes) {
                out.push((from, msg));
            }
        }
        out
    }
}
