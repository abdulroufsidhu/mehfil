//! Turning nearby peers into a game session.
//!
//! The host advertises an open session in its beacon. Joiners send `Join`
//! until they see themselves in the host's roster, which the host re-sends
//! a few times a second. Every message can be lost or repeated without harm,
//! so no reliability layer is needed. Starting is just a roster with
//! `started = true`, and from then on everyone builds the same rollback
//! session from the same roster.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::mesh::Mesh;
use crate::{PeerId, channel};

const ROSTER_EVERY: Duration = Duration::from_millis(250);
const JOIN_EVERY: Duration = Duration::from_millis(300);

/// What a host puts in its beacon.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct HostAdvert {
    pub session: u64,
    pub game_id: String,
    pub game_version: String,
    pub mode: u32,
    pub players: u8,
    pub max_players: u8,
    pub started: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Member {
    pub peer: PeerId,
    pub name: String,
    pub team: u8,
}

/// The session as the host sees it. A member's index is their player handle.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Roster {
    pub session: u64,
    pub game_id: String,
    pub game_version: String,
    pub mode: u32,
    pub param: u32,
    pub seed: u64,
    pub started: bool,
    pub members: Vec<Member>,
}

impl Roster {
    pub fn handle_of(&self, peer: PeerId) -> Option<usize> {
        self.members.iter().position(|m| m.peer == peer)
    }
}

#[derive(Serialize, Deserialize, Debug)]
enum Msg {
    Join { session: u64 },
    Leave { session: u64 },
    Roster(Roster),
}

/// A session advertised by someone nearby.
#[derive(Clone, Debug)]
pub struct Found {
    pub host: PeerId,
    pub host_name: String,
    pub rtt_ms: Option<f32>,
    pub advert: HostAdvert,
}

/// Lists open sessions for `game_id` among the mesh's peers.
pub fn browse(mesh: &Mesh, game_id: &str) -> Vec<Found> {
    let mut found: Vec<Found> = mesh
        .peers()
        .filter_map(|p| {
            let advert: HostAdvert = bincode::deserialize(&p.advert).ok()?;
            (advert.game_id == game_id).then(|| Found {
                host: p.id,
                host_name: p.name.clone(),
                rtt_ms: p.rtt_ms(),
                advert,
            })
        })
        .collect();
    found.sort_by_key(|f| f.host);
    found
}

pub enum Lobby {
    Host {
        roster: Roster,
        max_players: u8,
        next_roster: Instant,
    },
    Client {
        host: PeerId,
        session: u64,
        roster: Option<Roster>,
        next_join: Instant,
    },
}

impl Lobby {
    pub fn host(
        mesh: &Mesh,
        game_id: &str,
        game_version: &str,
        mode: u32,
        param: u32,
        max_players: u8,
    ) -> Self {
        let roster = Roster {
            session: crate::random_u64(),
            game_id: game_id.to_owned(),
            game_version: game_version.to_owned(),
            mode,
            param,
            seed: crate::random_u64(),
            started: false,
            members: vec![Member {
                peer: mesh.me,
                name: mesh.name.clone(),
                team: 0,
            }],
        };
        Self::Host {
            roster,
            max_players,
            next_roster: Instant::now(),
        }
    }

    pub fn join(found: &Found) -> Self {
        Self::Client {
            host: found.host,
            session: found.advert.session,
            roster: None,
            next_join: Instant::now(),
        }
    }

    pub fn roster(&self) -> Option<&Roster> {
        match self {
            Self::Host { roster, .. } => Some(roster),
            Self::Client { roster, .. } => roster.as_ref(),
        }
    }

    pub fn is_host(&self) -> bool {
        matches!(self, Self::Host { .. })
    }

    /// The roster, once the session has started.
    pub fn started(&self) -> Option<&Roster> {
        self.roster().filter(|r| r.started)
    }

    /// Host only: changes the game mode or its parameter before starting.
    pub fn configure(&mut self, mode: u32, param: u32) {
        if let Self::Host {
            roster,
            next_roster,
            ..
        } = self
        {
            if !roster.started && (roster.mode != mode || roster.param != param) {
                roster.mode = mode;
                roster.param = param;
                *next_roster = Instant::now();
            }
        }
    }

    /// Host only: locks the roster and starts the game for everyone.
    pub fn start(&mut self) {
        if let Self::Host {
            roster,
            next_roster,
            ..
        } = self
        {
            roster.started = true;
            *next_roster = Instant::now();
        }
    }

    /// Processes lobby messages and timers. Call every frame after `mesh.poll()`.
    pub fn update(&mut self, mesh: &mut Mesh) {
        let mut inbox = Vec::new();
        while let Some((from, bytes)) = mesh.recv(channel::LOBBY) {
            if let Ok(msg) = bincode::deserialize::<Msg>(&bytes) {
                inbox.push((from, msg));
            }
        }
        let now = Instant::now();
        match self {
            Self::Host {
                roster,
                max_players,
                next_roster,
            } => {
                for (from, msg) in inbox {
                    match msg {
                        Msg::Join { session } if session == roster.session => {
                            if roster.handle_of(from).is_none()
                                && !roster.started
                                && roster.members.len() < *max_players as usize
                            {
                                let name =
                                    mesh.peer(from).map(|p| p.name.clone()).unwrap_or_default();
                                let team = (roster.members.len() % 2) as u8;
                                roster.members.push(Member {
                                    peer: from,
                                    name,
                                    team,
                                });
                                *next_roster = now;
                            }
                        }
                        Msg::Leave { session } if session == roster.session && !roster.started => {
                            roster.members.retain(|m| m.peer != from);
                            *next_roster = now;
                        }
                        _ => {}
                    }
                }
                if !roster.started {
                    // Drop members whose device vanished.
                    let before = roster.members.len();
                    let me = mesh.me;
                    roster
                        .members
                        .retain(|m| m.peer == me || mesh.peer(m.peer).is_some());
                    if roster.members.len() != before {
                        *next_roster = now;
                    }
                }
                let advert = HostAdvert {
                    session: roster.session,
                    game_id: roster.game_id.clone(),
                    game_version: roster.game_version.clone(),
                    mode: roster.mode,
                    players: roster.members.len() as u8,
                    max_players: *max_players,
                    started: roster.started,
                };
                mesh.set_advert(bincode::serialize(&advert).unwrap_or_default());
                if now >= *next_roster {
                    *next_roster = now + ROSTER_EVERY;
                    let bytes =
                        bincode::serialize(&Msg::Roster(roster.clone())).unwrap_or_default();
                    let me = mesh.me;
                    for m in roster.members.iter().filter(|m| m.peer != me) {
                        mesh.send(m.peer, channel::LOBBY, &bytes);
                    }
                }
            }
            Self::Client {
                host,
                session,
                roster,
                next_join,
            } => {
                for (from, msg) in inbox {
                    if let Msg::Roster(r) = msg {
                        if from == *host && r.session == *session {
                            // Once started, the roster is frozen.
                            if !roster.as_ref().is_some_and(|old| old.started) {
                                *roster = Some(r);
                            }
                        }
                    }
                }
                let joined = roster
                    .as_ref()
                    .is_some_and(|r| r.handle_of(mesh.me).is_some());
                if !joined && now >= *next_join {
                    *next_join = now + JOIN_EVERY;
                    let bytes =
                        bincode::serialize(&Msg::Join { session: *session }).unwrap_or_default();
                    mesh.send(*host, channel::LOBBY, &bytes);
                }
                mesh.set_advert(Vec::new());
            }
        }
    }

    /// Leaves the session (best effort) and stops advertising.
    pub fn leave(&self, mesh: &mut Mesh) {
        if let Self::Client { host, session, .. } = self {
            let bytes = bincode::serialize(&Msg::Leave { session: *session }).unwrap_or_default();
            mesh.send(*host, channel::LOBBY, &bytes);
        }
        mesh.set_advert(Vec::new());
    }
}
