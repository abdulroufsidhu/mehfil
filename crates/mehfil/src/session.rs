//! Drives a game's simulation: solo, a local determinism check, or a
//! rollback session with peers over the mesh.

use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use bytemuck::Zeroable;
use ggrs::{
    Config, DesyncDetection, GgrsError, GgrsEvent, GgrsRequest, InputStatus, P2PSession,
    PlayerType, PredictRepeatLast, SessionBuilder, SessionState, SyncTestSession,
};
use mehfil_abi::{InitConfig, Input, InputFrame, MAX_PLAYERS, TICK_HZ};
use mehfil_net::PeerId;
use mehfil_net::ggrs_socket::MeshSocket;
use mehfil_net::lobby::Roster;
use mehfil_net::mesh::Mesh;

use crate::extension::Extension;
use crate::runtime::GameVm;

pub struct GgrsConfig;

impl Config for GgrsConfig {
    type Input = Input;
    type InputPredictor = PredictRepeatLast;
    type State = Vec<u8>;
    type Address = PeerId;
}

pub enum Driver {
    Solo,
    /// Rolls back and re-simulates every frame, comparing checksums.
    SyncTest(SyncTestSession<GgrsConfig>),
    P2P(P2PSession<GgrsConfig>),
}

#[derive(Default, Clone)]
pub struct SimStats {
    pub frame: i32,
    pub rollbacks: u64,
    pub resimulated: u64,
    pub last_step_ms: f32,
    pub worst_tick_ms: f32,
    /// Total time spent in ticks, and how many: for the average.
    pub total_tick_ms: f64,
    pub ticks: u64,
    pub desyncs: u32,
    pub status: String,
}

pub struct Sim {
    pub vm: GameVm,
    pub driver: Driver,
    pub local: usize,
    pub num_players: usize,
    pub names: Vec<String>,
    pub stats: SimStats,
    pub ended: Option<String>,
    pub mode: u32,
    pub param: u32,
    /// Set once the game reports the match over.
    pub outcome: Option<Outcome>,
    /// The local player's skills, read after every update.
    pub skills: Option<mehfil_abi::SkillBar>,
    /// The game's id and actions, for its control bindings.
    pub game: String,
    pub actions: Vec<crate::controls::ActionDecl>,
    accumulator: Duration,
    last: Option<Instant>,
}

/// The end of a match, as shown over the game.
pub struct Outcome {
    pub result: mehfil_abi::MatchResult,
    /// Place in the high-score table, if it made it (0 is a new best).
    pub rank: Option<usize>,
    pub top: Vec<crate::scores::Entry>,
    /// Label for `result.stat`.
    pub stat_name: Option<String>,
}

pub struct Setup {
    pub mode: u32,
    pub param: u32,
    pub seed: u64,
    pub teams: Vec<u8>,
    pub names: Vec<String>,
    pub local: usize,
}

impl Sim {
    fn boot(ext: &Extension, setup: &Setup, driver: Driver) -> Result<Self, String> {
        let mut vm = GameVm::load(ext)?;
        let mut teams = [0u8; MAX_PLAYERS];
        for (i, t) in setup.teams.iter().take(MAX_PLAYERS).enumerate() {
            teams[i] = *t;
        }
        vm.set_player_names(setup.names.clone());
        vm.init(&InitConfig {
            seed: setup.seed,
            num_players: setup.teams.len() as u32,
            mode: setup.mode,
            teams,
            param: setup.param,
            _pad: 0,
        })?;
        Ok(Self {
            vm,
            driver,
            local: setup.local,
            num_players: setup.teams.len(),
            names: setup.names.clone(),
            stats: SimStats::default(),
            ended: None,
            mode: setup.mode,
            param: setup.param,
            outcome: None,
            skills: None,
            game: ext.id().to_owned(),
            actions: ext.manifest.actions(),
            accumulator: Duration::ZERO,
            last: None,
        })
    }

    pub fn solo(ext: &Extension, mode: u32, param: u32, name: &str) -> Result<Self, String> {
        let setup = Setup {
            mode,
            param,
            seed: seed_now(),
            teams: vec![0],
            names: vec![name.to_owned()],
            local: 0,
        };
        Self::boot(ext, &setup, Driver::Solo)
    }

    pub fn sync_test(ext: &Extension, mode: u32, param: u32, name: &str) -> Result<Self, String> {
        let session = SessionBuilder::<GgrsConfig>::new()
            .with_num_players(1)
            .map_err(|e| e.to_string())?
            .with_check_distance(4)
            .add_player(PlayerType::Local, 0)
            .map_err(|e| e.to_string())?
            .start_synctest_session()
            .map_err(|e| e.to_string())?;
        let setup = Setup {
            mode,
            param,
            seed: seed_now(),
            teams: vec![0],
            names: vec![name.to_owned()],
            local: 0,
        };
        Self::boot(ext, &setup, Driver::SyncTest(session))
    }

    pub fn online(
        ext: &Extension,
        roster: &Roster,
        mesh: Arc<Mesh>,
        input_delay: usize,
    ) -> Result<Self, String> {
        let me = mesh.me;
        let local = roster.handle_of(me).ok_or("not in the roster")?;
        let mut builder = SessionBuilder::<GgrsConfig>::new()
            .with_num_players(roster.members.len())
            .map_err(|e| e.to_string())?
            .with_fps(TICK_HZ as usize)
            .map_err(|e| e.to_string())?
            .with_input_delay(input_delay)
            .with_max_prediction_window(8)
            .with_desync_detection_mode(DesyncDetection::On { interval: 30 })
            .with_disconnect_timeout(Duration::from_secs(4))
            .with_disconnect_notify_delay(Duration::from_millis(600));
        for (handle, m) in roster.members.iter().enumerate() {
            let kind = if m.peer == me {
                PlayerType::Local
            } else {
                PlayerType::Remote(m.peer)
            };
            builder = builder
                .add_player(kind, handle)
                .map_err(|e| e.to_string())?;
        }
        let session = builder
            .start_p2p_session(MeshSocket::new(mesh))
            .map_err(|e| e.to_string())?;
        let setup = Setup {
            mode: roster.mode,
            param: roster.param,
            seed: roster.seed,
            teams: roster.members.iter().map(|m| m.team).collect(),
            names: roster.members.iter().map(|m| m.name.clone()).collect(),
            local,
        };
        Self::boot(ext, &setup, Driver::P2P(session))
    }

    /// Solo only: skips the time that passes until the next update, so the
    /// game stands still while the menu is open.
    pub fn hold(&mut self) {
        self.last = None;
        self.accumulator = Duration::ZERO;
    }

    /// Whether the game can stand still: only when nobody else is in it.
    pub fn can_pause(&self) -> bool {
        !matches!(self.driver, Driver::P2P(_))
    }

    /// Advances as many ticks as real time asks for. Call once per rendered frame.
    pub fn update(&mut self, input: Input) {
        if self.ended.is_some() {
            return;
        }
        let now = Instant::now();
        let dt = self.last.map(|l| now - l).unwrap_or_default();
        self.last = Some(now);
        self.accumulator += dt.min(Duration::from_millis(250));

        let mut tick = Duration::from_secs_f64(1.0 / TICK_HZ as f64);
        if let Driver::P2P(session) = &mut self.driver {
            session.poll_remote_clients();
            let events: Vec<_> = session.events().collect();
            let running = session.current_state() == SessionState::Running;
            let ahead = session.frames_ahead();
            for e in events {
                self.on_event(e);
            }
            if !running {
                self.stats.status = "Connecting…".into();
                self.accumulator = Duration::ZERO;
                return;
            }
            // Running ahead of peers forces them into longer rollbacks: slow down a little.
            if ahead > 0 {
                tick = tick.mul_f32(1.1);
            }
            self.stats.status.clear();
        }

        let mut ticks = 0;
        while self.accumulator >= tick && ticks < 4 {
            self.accumulator -= tick;
            ticks += 1;
            let t0 = Instant::now();
            if let Err(e) = self.tick(input) {
                self.ended = Some(e);
                return;
            }
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            self.stats.worst_tick_ms = self.stats.worst_tick_ms.max(ms);
            self.stats.total_tick_ms += ms as f64;
            self.stats.ticks += 1;
        }
        if ticks == 4 {
            // Too far behind (e.g. the window was dragged): drop the backlog.
            self.accumulator = Duration::ZERO;
        }
    }

    fn tick(&mut self, input: Input) -> Result<(), String> {
        let requests = match &mut self.driver {
            Driver::Solo => {
                let mut frame = InputFrame::zeroed();
                frame.inputs[0] = input;
                frame.connected = 1;
                let t0 = Instant::now();
                self.vm.step(&frame)?;
                self.stats.last_step_ms = t0.elapsed().as_secs_f32() * 1000.0;
                self.stats.frame += 1;
                return Ok(());
            }
            Driver::SyncTest(s) => {
                s.add_local_input(0, input).map_err(|e| e.to_string())?;
                match s.advance_frame() {
                    Ok(r) => r,
                    Err(GgrsError::MismatchedChecksum { current_frame, .. }) => {
                        return Err(format!("determinism check failed at frame {current_frame}"));
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            Driver::P2P(s) => {
                for h in s.local_player_handles() {
                    s.add_local_input(h, input).map_err(|e| e.to_string())?;
                }
                match s.advance_frame() {
                    Ok(r) => r,
                    Err(GgrsError::PredictionThreshold) | Err(GgrsError::NotSynchronized) => {
                        return Ok(());
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
        };
        self.handle(requests)
    }

    fn handle(&mut self, requests: Vec<GgrsRequest<GgrsConfig>>) -> Result<(), String> {
        let mut rolled_back = false;
        for request in requests {
            match request {
                GgrsRequest::SaveGameState { cell, frame } => {
                    let mut buf = Vec::with_capacity(self.vm.state_len());
                    self.vm.save_into(&mut buf);
                    cell.save(frame, Some(buf), Some(self.vm.checksum()));
                }
                GgrsRequest::LoadGameState { cell, frame } => {
                    let data = cell
                        .data()
                        .ok_or("rollback to a frame that was never saved")?;
                    self.vm.restore(&data);
                    self.stats.frame = frame;
                    rolled_back = true;
                }
                GgrsRequest::AdvanceFrame { inputs } => {
                    let mut frame = InputFrame::zeroed();
                    for (i, (input, status)) in inputs.iter().enumerate().take(MAX_PLAYERS) {
                        frame.inputs[i] = *input;
                        if *status != InputStatus::Disconnected {
                            frame.connected |= 1 << i;
                        }
                    }
                    let t0 = Instant::now();
                    self.vm.step(&frame)?;
                    self.stats.last_step_ms = t0.elapsed().as_secs_f32() * 1000.0;
                    self.stats.frame += 1;
                    if rolled_back {
                        self.stats.resimulated += 1;
                    }
                }
            }
        }
        if rolled_back {
            self.stats.rollbacks += 1;
        }
        Ok(())
    }

    fn on_event(&mut self, event: GgrsEvent<GgrsConfig>) {
        match event {
            GgrsEvent::Disconnected { addr } => {
                let who = self.name_of(addr);
                println!("mehfil: {who} disconnected");
            }
            GgrsEvent::NetworkInterrupted { addr, .. } => {
                println!("mehfil: connection to {} interrupted", self.name_of(addr));
            }
            GgrsEvent::DesyncDetected { frame, addr, .. } => {
                self.stats.desyncs += 1;
                eprintln!(
                    "mehfil: DESYNC with {} at frame {frame}",
                    self.name_of(addr)
                );
            }
            _ => {}
        }
    }

    fn name_of(&self, peer: PeerId) -> String {
        if let Driver::P2P(s) = &self.driver {
            if let Some(&h) = s.handles_by_address(peer).first() {
                return self.names.get(h).cloned().unwrap_or_default();
            }
        }
        peer.to_string()
    }

    /// GGRS's view of each remote player: (name, ping ms, frames behind).
    pub fn remote_stats(&self) -> Vec<(String, u128, i32)> {
        let Driver::P2P(s) = &self.driver else {
            return Vec::new();
        };
        s.remote_player_handles()
            .into_iter()
            .filter_map(|h| {
                let st = s.network_stats(h).ok()?;
                Some((
                    self.names.get(h).cloned().unwrap_or_default(),
                    st.ping,
                    st.remote_frames_behind,
                ))
            })
            .collect()
    }
}

fn seed_now() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
}
