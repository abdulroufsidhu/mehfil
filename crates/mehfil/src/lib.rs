//! Mehfil: a platform for games played together by people in the same room.
//!
//! The platform owns the window, input, rendering and networking. Games are
//! sandboxed WebAssembly extensions that only describe their rules and what
//! to draw. A game that asks for multiplayer gets hosting, joining and
//! rollback over every link between nearby devices. A game that does not ask
//! gets no networking at all.

pub mod controls;
pub mod extension;
mod input;
pub mod launcher;
mod render;
pub mod runtime;
mod scores;
mod session;
pub mod store;
mod touch;
mod ui;

use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use bevy::prelude::*;
use bevy::window::{PresentMode, PrimaryWindow};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass};
use mehfil_net::lobby::{self, Lobby};
use mehfil_net::mesh::{Mesh, MeshState, Policy};

use extension::Extension;
use session::Sim;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Library,
    Lobby,
    Playing,
}

/// What to do on launch without clicking: for testing and demos.
#[derive(Clone, Debug, Default)]
pub struct Opts {
    pub name: Option<String>,
    pub game: Option<String>,
    pub solo: bool,
    pub synctest: bool,
    /// Host and start once this many players are in.
    pub host: Option<usize>,
    pub join: bool,
    pub mode: Option<u32>,
    pub param: Option<u32>,
    pub bot: bool,
    pub log_net: bool,
    pub policy: Option<Policy>,
    pub delay: Option<usize>,
    pub no_vsync: bool,
    /// Quit after this many seconds (automated tests).
    pub quit_after: Option<f32>,
}

/// All platform state. Lives on the main thread, because the rollback session
/// is single-threaded. The mesh runs its own I/O threads behind it.
pub struct Platform {
    pub opts: Opts,
    pub name: String,
    pub exts: Vec<Extension>,
    pub ext_errors: Vec<String>,
    pub selected: usize,
    pub mode: u32,
    pub param: u32,
    pub mesh: Option<Arc<Mesh>>,
    pub mesh_error: Option<String>,
    pub policy: Policy,
    pub input_delay: usize,
    pub lobby: Option<Lobby>,
    pub sim: Option<Sim>,
    pub screen: Screen,
    pub notice: Option<String>,
    pub show_net: bool,
    /// Where the local player aims, in window pixels: the game draws its own
    /// crosshair there (the system cursor is hidden while playing).
    pub crosshair: Option<Vec2>,
    /// Show on-screen touch controls.
    pub touch_seen: bool,
    /// A gamepad is connected: label skills with its buttons.
    pub pad_seen: bool,
    /// The launcher page shown on the library screen.
    pub page: launcher::Page,
    /// This frame's menu input (keyboard, gamepad, Back button).
    pub nav: launcher::NavInput,
    pub focus: launcher::Focus,
    pub last_view: Option<(Screen, launcher::Page)>,
    /// The game catalog and downloads.
    pub store: store::Store,
    /// High scores of every game on this device.
    pub scores: scores::Scores,
    /// Control bindings, and the current game's, resolved each frame.
    pub controls: controls::Controls,
    pub live: controls::Live,
    /// The menu over a running match, when open.
    pub menu: Option<launcher::Menu>,
    pub menu_last: Option<launcher::Menu>,
    /// A control waiting for the next key or button pressed.
    pub capture: Option<controls::Capture>,
    /// The pointer is over the control being captured (clicking it with a
    /// mouse button binds that button).
    pub capture_hover: bool,
    /// Input this frame went to capturing a control: menus and the game
    /// ignore it.
    pub eat_input: bool,
    /// Touch controls: what the fingers are doing, and where the buttons are.
    pub touch: touch::TouchState,
    pub touch_layout: touch::Layout,
    /// The touch control selected in the layout editor.
    pub layout_sel: Option<String>,
    /// A physical keyboard has been used (touch devices hide its column
    /// otherwise).
    pub keyboard_seen: bool,
    started_at: Instant,
    last_log: Instant,
    /// Frames drawn since start, for the exit summary.
    frames: u64,
}

impl Platform {
    fn new(opts: Opts) -> Self {
        let (exts, ext_errors) = extension::discover();
        for e in &ext_errors {
            eprintln!("mehfil: {e}");
        }
        let selected = opts
            .game
            .as_ref()
            .and_then(|g| exts.iter().position(|e| e.id() == g))
            .unwrap_or(0);
        let name = opts.name.clone().unwrap_or_else(default_name);
        let mut p = Self {
            policy: opts.policy.unwrap_or_default(),
            input_delay: opts.delay.unwrap_or(1),
            opts,
            name,
            exts,
            ext_errors,
            selected,
            mode: 0,
            param: 0,
            mesh: None,
            mesh_error: None,
            lobby: None,
            sim: None,
            screen: Screen::Library,
            notice: None,
            show_net: false,
            crosshair: None,
            page: launcher::Page::Home,
            nav: launcher::NavInput::default(),
            focus: launcher::Focus::default(),
            last_view: None,
            store: store::Store::new(),
            scores: scores::Scores::load(),
            controls: controls::Controls::load(),
            live: controls::Live::default(),
            menu: None,
            menu_last: None,
            capture: None,
            capture_hover: false,
            eat_input: false,
            keyboard_seen: false,
            touch: touch::TouchState::default(),
            touch_layout: touch::Layout::default(),
            layout_sel: None,
            touch_seen: cfg!(target_os = "android") || cfg!(target_os = "ios"),
            pad_seen: false,
            started_at: Instant::now(),
            last_log: Instant::now(),
            frames: 0,
        };
        p.select(selected);
        if let Some(m) = p.opts.mode {
            p.set_mode(m);
        }
        if let Some(v) = p.opts.param {
            p.param = v;
        }
        p.show_net = p.opts.log_net;
        if p.exts.is_empty() {
            // Nothing to play yet: start where games are.
            p.page = launcher::Page::Store;
        }
        p
    }

    /// Takes in games that finished downloading.
    fn poll_store(&mut self) {
        for result in self.store.poll() {
            match result {
                Ok(ext) => {
                    let id = ext.id().to_owned();
                    let first = self.exts.is_empty();
                    match self.exts.iter().position(|e| e.id() == id) {
                        Some(i) => self.exts[i] = ext,
                        None => self.exts.push(ext),
                    }
                    let i = self.exts.iter().position(|e| e.id() == id).unwrap_or(0);
                    if first || i == self.selected {
                        self.select(i);
                    }
                }
                Err(e) => eprintln!("mehfil: install failed: {e}"),
            }
        }
    }

    /// Removes an installed game.
    pub fn uninstall(&mut self, id: &str) {
        let Some(i) = self.exts.iter().position(|e| e.id() == id) else {
            return;
        };
        match store::uninstall(&self.exts[i]) {
            Ok(()) => {
                self.exts.remove(i);
                if self.selected >= i && self.selected > 0 {
                    self.selected -= 1;
                }
                self.select(self.selected.min(self.exts.len().saturating_sub(1)));
            }
            Err(e) => self.notice = Some(format!("Could not remove the game: {e}")),
        }
    }

    pub fn ext(&self) -> Option<&Extension> {
        self.exts.get(self.selected)
    }

    pub fn select(&mut self, i: usize) {
        self.selected = i;
        let first_mode = self
            .ext()
            .and_then(|e| e.manifest.modes.first())
            .map(|m| m.id)
            .unwrap_or(0);
        self.set_mode(first_mode);
        self.sync_networking();
    }

    pub fn set_mode(&mut self, mode: u32) {
        self.mode = mode;
        self.param = self
            .ext()
            .and_then(|e| e.mode(mode))
            .map(|m| m.param_default)
            .unwrap_or(0);
    }

    /// Networking exists only while a game that asked for it is selected.
    fn sync_networking(&mut self) {
        let wants = self.ext().is_some_and(|e| e.multiplayer().is_some());
        if cfg!(target_arch = "wasm32") {
            // Browsers have no raw UDP (and no threads here). Web players
            // will join over WebRTC; until then the web build plays solo.
            if wants {
                self.mesh_error = Some("not available in the browser yet".to_owned());
            }
            return;
        }
        if wants && self.mesh.is_none() {
            match Mesh::new(&self.name) {
                Ok(m) => {
                    m.set_policy(self.policy);
                    self.mesh = Some(Arc::new(m));
                    self.mesh_error = None;
                }
                Err(e) => self.mesh_error = Some(e.to_string()),
            }
        } else if !wants && self.mesh.is_some() && self.lobby.is_none() {
            self.mesh = None;
        }
    }

    pub fn set_policy(&mut self, policy: Policy) {
        self.policy = policy;
        if let Some(m) = &self.mesh {
            m.set_policy(policy);
        }
    }

    pub fn rename(&mut self, name: String) {
        if let Some(m) = &self.mesh {
            m.set_name(&name);
        }
        self.name = name;
    }

    pub fn play_solo(&mut self) {
        let Some(ext) = self.ext().cloned() else {
            return;
        };
        let r = if self.opts.synctest {
            Sim::sync_test(&ext, self.mode, self.param, &self.name)
        } else {
            Sim::solo(&ext, self.mode, self.param, &self.name)
        };
        match r {
            Ok(sim) => {
                self.sim = Some(sim);
                self.screen = Screen::Playing;
            }
            Err(e) => {
                self.notice = Some(format!("Could not start {}: {e}", ext.manifest.game.name))
            }
        }
    }

    pub fn host(&mut self) {
        let (Some(ext), Some(mesh)) = (self.ext().cloned(), self.mesh.clone()) else {
            return;
        };
        let max = ext.multiplayer().map(|m| m.max_players).unwrap_or(1);
        let lobby = Lobby::host(
            &mesh,
            ext.id(),
            &ext.manifest.game.version,
            self.mode,
            self.param,
            max,
        );
        self.lobby = Some(lobby);
        self.screen = Screen::Lobby;
    }

    pub fn join(&mut self, found: &lobby::Found) {
        let Some(ext) = self.ext() else { return };
        if found.advert.game_version != ext.manifest.game.version {
            self.notice = Some(format!(
                "{} is running version {}, you have {}",
                found.host_name, found.advert.game_version, ext.manifest.game.version
            ));
            return;
        }
        self.lobby = Some(Lobby::join(found));
        self.screen = Screen::Lobby;
    }

    /// Records the match once the game says it is over.
    fn check_result(&mut self) {
        let Some(sim) = self.sim.as_mut() else { return };
        if sim.outcome.is_some() {
            return;
        }
        let Some(result) = sim.vm.result(sim.local as u32) else {
            return;
        };
        if result.over == 0 {
            return;
        }
        let (mode, param) = (sim.mode, sim.param);
        let Some(ext) = self.exts.get(self.selected) else {
            return;
        };
        let m = ext.mode(mode);
        let keep = m.is_some_and(|m| m.scores) && !self.opts.bot;
        let stat_name = m.and_then(|m| m.stat_name.clone());
        let id = ext.id().to_owned();
        let rank = if keep {
            self.scores.record(
                &id,
                mode,
                param,
                scores::Entry {
                    score: result.score,
                    stat: result.stat,
                    name: self.name.clone(),
                    when: scores::now(),
                },
            )
        } else {
            None
        };
        eprintln!(
            "mehfil: match over: score {} stat {} rank {rank:?}",
            result.score, result.stat
        );
        let top = if keep {
            self.scores.top(&id, mode, param).to_vec()
        } else {
            Vec::new()
        };
        if let Some(sim) = self.sim.as_mut() {
            sim.outcome = Some(session::Outcome {
                result,
                rank,
                top,
                stat_name,
            });
        }
    }

    /// Whether the match can be restarted from its end screen: only alone,
    /// since everyone in a shared match would have to agree.
    pub fn can_replay(&self) -> bool {
        self.sim
            .as_ref()
            .is_some_and(|s| !matches!(s.driver, session::Driver::P2P(_)))
    }

    /// Starts the same match again with the same mode and setting.
    pub fn replay(&mut self) {
        let Some((mode, param)) = self.sim.as_ref().map(|s| (s.mode, s.param)) else {
            return;
        };
        self.mode = mode;
        self.param = param;
        self.play_solo();
    }

    pub fn leave(&mut self) {
        if let (Some(lobby), Some(mesh)) = (&self.lobby, &self.mesh) {
            lobby.leave(mesh);
        }
        self.lobby = None;
        self.sim = None;
        self.menu = None;
        self.capture = None;
        self.touch.clear();
        self.screen = Screen::Library;
        self.sync_networking();
    }

    /// The on-screen buttons the running game wants: its button actions,
    /// except the main one when an aim stick fires it. A game that declares
    /// no actions gets one per skill it lists, or just dash.
    pub fn touch_items(&self) -> Vec<touch::Item> {
        use controls::ActionKind;
        let Some(sim) = &self.sim else {
            return Vec::new();
        };
        let skills: Vec<mehfil_abi::Skill> = sim
            .skills
            .map(|b| b.skills[..b.count as usize].to_vec())
            .unwrap_or_default();
        let skill_name = |bit: u16| {
            skills
                .iter()
                .find(|k| k.button == bit)
                .map(|k| k.name().to_owned())
        };
        if sim.actions == controls::legacy_actions() {
            if skills.is_empty() {
                return vec![touch::Item {
                    id: "skill1".into(),
                    bit: mehfil_abi::buttons::DASH,
                    cast: controls::Cast::Tap,
                    range: 0.0,
                    label: "Dash".into(),
                }];
            }
            return skills
                .iter()
                .map(|k| touch::Item {
                    id: format!("bit{}", k.button.trailing_zeros()),
                    bit: k.button,
                    cast: controls::Cast::Tap,
                    range: 0.0,
                    label: k.name().to_owned(),
                })
                .collect();
        }
        let has_aim = sim.actions.iter().any(|a| a.kind == ActionKind::Aim);
        sim.actions
            .iter()
            .filter(|a| a.kind == ActionKind::Button && !(has_aim && a.bit == 0))
            .map(|a| touch::Item {
                id: a.id.clone(),
                bit: a.mask(),
                cast: a.cast,
                range: a.range,
                label: skill_name(a.mask()).unwrap_or_else(|| a.name.clone()),
            })
            .collect()
    }

    /// The running game's touch layout on a screen of `size`.
    pub fn touch_layout_for(&self, size: Vec2) -> touch::Layout {
        let game = self.sim.as_ref().map(|s| s.game.as_str()).unwrap_or("");
        touch::layout(
            size,
            &self.touch_items(),
            &self.controls.touch,
            self.controls.layouts.get(game),
        )
    }

    pub fn browse(&self) -> Vec<lobby::Found> {
        match (&self.mesh, self.ext()) {
            (Some(m), Some(e)) => lobby::browse(m, e.id())
                .into_iter()
                .filter(|f| !f.advert.started)
                .collect(),
            _ => Vec::new(),
        }
    }
}

fn default_name() -> String {
    for var in ["MEHFIL_NAME", "USER", "USERNAME"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                let mut c = v.chars();
                return c
                    .next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or(v);
            }
        }
    }
    "Player".into()
}

/// Networking, lobby, and the hand-off from lobby to game.
fn net_system(mut p: NonSendMut<Platform>, mut exit: MessageWriter<AppExit>) {
    let p = &mut *p;
    if let Some(mesh) = p.mesh.clone() {
        // The mesh receives on its own threads; this only drives the lobby.
        if let Some(lobby) = &mut p.lobby {
            lobby.update(&mesh);
        }

        // Automation: host waits for N players, joiner picks the first session.
        if p.screen == Screen::Library && p.lobby.is_none() {
            if p.opts.host.is_some() {
                p.host();
            } else if p.opts.join {
                if let Some(f) = p.browse().into_iter().next() {
                    p.join(&f);
                }
            }
        }
        if let (Some(want), Some(lobby)) = (p.opts.host, &mut p.lobby) {
            if lobby
                .roster()
                .is_some_and(|r| r.members.len() >= want && !r.started)
            {
                lobby.start();
            }
        }

        if p.screen == Screen::Lobby && p.sim.is_none() {
            if let Some(roster) = p.lobby.as_ref().and_then(|l| l.started()).cloned() {
                let ext = p.exts.iter().find(|e| e.id() == roster.game_id).cloned();
                match ext {
                    Some(ext) => match Sim::online(&ext, &roster, mesh.clone(), p.input_delay) {
                        Ok(sim) => {
                            p.sim = Some(sim);
                            p.screen = Screen::Playing;
                        }
                        Err(e) => {
                            p.notice = Some(format!("Could not start: {e}"));
                            p.leave();
                        }
                    },
                    None => {
                        p.notice = Some(format!("{} is not installed", roster.game_id));
                        p.leave();
                    }
                }
            }
        }

        if p.opts.log_net && p.last_log.elapsed() > Duration::from_secs(2) {
            p.last_log = Instant::now();
            log_net(p, &mesh.view());
        }
    }

    if p.screen == Screen::Library && p.sim.is_none() && p.lobby.is_none() && p.opts.solo {
        p.opts.solo = false;
        p.play_solo();
    }
    if let Some(secs) = p.opts.quit_after {
        if p.started_at.elapsed().as_secs_f32() > secs {
            if let Some(sim) = &p.sim {
                println!(
                    "mehfil: exit frame={} rollbacks={} resimulated={} desyncs={} worst_tick_ms={:.2} avg_tick_ms={:.3} fps={:.0}",
                    sim.stats.frame,
                    sim.stats.rollbacks,
                    sim.stats.resimulated,
                    sim.stats.desyncs,
                    sim.stats.worst_tick_ms,
                    sim.stats.total_tick_ms / sim.stats.ticks.max(1) as f64,
                    p.frames as f32 / p.started_at.elapsed().as_secs_f32()
                );
            }
            exit.write(AppExit::Success);
        }
    }
}

fn log_net(p: &Platform, mesh: &MeshState) {
    for peer in mesh.peers() {
        let mut line = format!("net: {} [{}] dup={}", peer.name, peer.id, peer.duplicates);
        for path in &peer.paths {
            let total_first: u64 = peer.paths.iter().map(|p| p.first).sum::<u64>().max(1);
            line += &format!(
                " | {} {} rtt={} jit={:.1} loss={:.0}% first={:.0}%",
                mesh.links()[path.link].name,
                path.addr,
                path.rtt_ms
                    .map(|r| format!("{r:.2}ms"))
                    .unwrap_or("-".into()),
                path.jitter_ms,
                path.loss() * 100.0,
                path.first as f64 * 100.0 / total_first as f64
            );
        }
        println!("{line}");
    }
    if let Some(sim) = &p.sim {
        println!(
            "sim: frame={} step={:.2}ms rollbacks={} resim={} desyncs={} {}",
            sim.stats.frame,
            sim.stats.last_step_ms,
            sim.stats.rollbacks,
            sim.stats.resimulated,
            sim.stats.desyncs,
            sim.stats.status
        );
    }
}

/// Menu input for the launcher: arrow keys, Enter and Esc, a gamepad's D-pad,
/// left stick and face buttons, and Android's Back button. The stick repeats
/// while held, like a key.
/// While a control waits to be rebound, the next key or button pressed
/// goes to it, and nothing else sees that input.
fn capture_system(
    mut p: NonSendMut<Platform>,
    keys: Res<ButtonInput<KeyCode>>,
    logical: Res<ButtonInput<bevy::input::keyboard::Key>>,
    mouse: Res<ButtonInput<MouseButton>>,
    gamepads: Query<&Gamepad>,
) {
    use controls::{Control, Device};
    let p = &mut *p;
    p.eat_input = false;
    let Some(cap) = p.capture.clone() else { return };
    p.eat_input = true;
    let cancel = keys.just_pressed(KeyCode::Escape)
        || logical.just_pressed(bevy::input::keyboard::Key::BrowserBack)
        || gamepads
            .iter()
            .any(|g| g.just_pressed(GamepadButton::Start));
    if cancel {
        p.capture = None;
        return;
    }
    let actions = match &cap.scope {
        controls::Scope::Global => controls::global_actions(),
        controls::Scope::Game(_) => match &p.sim {
            Some(sim) => sim.actions.clone(),
            None => {
                p.capture = None;
                return;
            }
        },
    };
    let got = match cap.device {
        Device::Keys => {
            if keys.any_just_pressed([KeyCode::Backspace, KeyCode::Delete]) {
                p.controls.clear(&actions, &cap);
                p.capture = None;
                return;
            }
            let key = keys
                .get_just_pressed()
                .map(|&k| Control::Key(k))
                .find(|c| c.bindable());
            // A mouse button binds only when clicked on the box waiting for
            // it; clicking anywhere else gives up.
            let click = mouse.get_just_pressed().next().copied();
            match (key, click) {
                (Some(k), _) => Some(k),
                (None, Some(m)) if p.capture_hover => {
                    Some(Control::Mouse(m)).filter(|c| c.bindable())
                }
                (None, Some(_)) => {
                    p.capture = None;
                    return;
                }
                (None, None) => None,
            }
        }
        Device::Pad => gamepads
            .iter()
            .flat_map(|g| g.get_just_pressed())
            .map(|&b| Control::Pad(b))
            .find(|c| c.bindable()),
    };
    if let Some(c) = got {
        p.controls.assign(&actions, &cap, c);
        p.capture = None;
    }
}

fn nav_system(
    mut p: NonSendMut<Platform>,
    keys: Res<ButtonInput<KeyCode>>,
    logical: Res<ButtonInput<bevy::input::keyboard::Key>>,
    gamepads: Query<&Gamepad>,
    time: Res<Time>,
    mut stick: Local<(Option<launcher::Dir>, f32)>,
) {
    use launcher::Dir;
    p.frames += 1;
    p.poll_store();
    let mut nav = launcher::NavInput::default();
    if keys.get_just_pressed().next().is_some() {
        p.keyboard_seen = true;
    }
    if p.eat_input || (p.screen == Screen::Playing && p.menu.is_none()) {
        nav.gamepad = gamepads.iter().next().is_some();
        p.nav = nav;
        return;
    }
    for (k, d) in [
        (KeyCode::ArrowUp, Dir::Up),
        (KeyCode::ArrowDown, Dir::Down),
        (KeyCode::ArrowLeft, Dir::Left),
        (KeyCode::ArrowRight, Dir::Right),
    ] {
        if keys.just_pressed(k) {
            nav.dir = Some(d);
        }
    }
    nav.accept = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]);
    nav.back = keys.any_just_pressed([KeyCode::Escape, KeyCode::BrowserBack])
        || logical.just_pressed(bevy::input::keyboard::Key::BrowserBack);

    let mut held = None;
    for pad in gamepads.iter() {
        nav.gamepad = true;
        for (b, d) in [
            (GamepadButton::DPadUp, Dir::Up),
            (GamepadButton::DPadDown, Dir::Down),
            (GamepadButton::DPadLeft, Dir::Left),
            (GamepadButton::DPadRight, Dir::Right),
        ] {
            if pad.just_pressed(b) {
                nav.dir = Some(d);
            }
        }
        nav.accept |= pad.just_pressed(GamepadButton::South);
        nav.back |= pad.just_pressed(GamepadButton::East);
        nav.x |= pad.just_pressed(GamepadButton::West);
        nav.y |= pad.just_pressed(GamepadButton::North);
        let l = pad.left_stick();
        if l.length() > 0.6 {
            held = Some(if l.x.abs() > l.y.abs() {
                if l.x > 0.0 { Dir::Right } else { Dir::Left }
            } else if l.y > 0.0 {
                Dir::Up
            } else {
                Dir::Down
            });
        }
    }
    // Stick: move once on push, then repeat while held.
    let (last, timer) = &mut *stick;
    if held != *last {
        *last = held;
        *timer = 0.35;
        if held.is_some() {
            nav.dir = held;
        }
    } else if held.is_some() {
        *timer -= time.delta_secs();
        if *timer <= 0.0 {
            *timer = 0.12;
            nav.dir = held;
        }
    }
    p.nav = nav;
}

/// Hides the system cursor while playing with mouse and keyboard; the game
/// draws a crosshair instead. (Some desktops also hide the cursor whenever a
/// key is pressed, which would otherwise leave the player blind.)
fn cursor_system(
    p: NonSend<Platform>,
    mut cursors: Query<&mut bevy::window::CursorOptions, With<PrimaryWindow>>,
) {
    let visible = !(p.screen == Screen::Playing && p.crosshair.is_some() && !p.show_net);
    for mut c in &mut cursors {
        if c.visible != visible {
            c.visible = visible;
        }
    }
}

/// Reads input and advances the game.
#[allow(clippy::too_many_arguments)]
fn play_system(
    mut p: NonSendMut<Platform>,
    keys: Res<ButtonInput<KeyCode>>,
    logical: Res<ButtonInput<bevy::input::keyboard::Key>>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    windows: Query<&Window, With<PrimaryWindow>>,
    gamepads: Query<&Gamepad>,
    time: Res<Time>,
    mut egui: EguiContexts,
) {
    let p = &mut *p;
    // Android's Back button only has a logical key, no physical key code.
    let back = keys.just_pressed(KeyCode::BrowserBack)
        || logical.just_pressed(bevy::input::keyboard::Key::BrowserBack);
    if keys.just_pressed(KeyCode::F3) {
        p.show_net = !p.show_net;
    }
    if touches.iter().next().is_some() {
        p.touch_seen = true;
    }
    if p.screen != Screen::Playing {
        // Menus take Back through `nav_system`.
        return;
    }
    p.pad_seen = gamepads.iter().next().is_some();
    let pad_start = gamepads
        .iter()
        .any(|g| g.just_pressed(GamepadButton::Start));
    let over = p.sim.as_ref().is_some_and(|s| s.outcome.is_some());
    if !p.eat_input {
        if p.menu.is_none() {
            // Esc, Back and Start open the menu. (At the end of a match,
            // Start plays again instead; see below.)
            let start = pad_start && !(over && p.can_replay());
            if back || keys.just_pressed(KeyCode::Escape) || start {
                p.menu = Some(launcher::Menu::Main);
                // This press opened the menu; it must not also act in it.
                p.nav = launcher::NavInput::default();
            }
        } else if pad_start {
            p.menu = None;
        }
    }
    if let Some(sim) = p.sim.as_ref() {
        p.live = p.controls.live(&sim.game, &sim.actions);
    }
    if p.menu.is_some() {
        p.crosshair = None;
        // Fingers lifted while the menu was up would leave casts hanging.
        p.touch.clear();
        let Some(sim) = p.sim.as_mut() else { return };
        if sim.can_pause() {
            // Alone: the game stands still.
            sim.hold();
        } else {
            // Others keep playing: this player stands still.
            sim.update(mehfil_abi::Input::default());
            sim.skills = sim.vm.skills(sim.local as u32);
            p.check_result();
        }
        if let Some(reason) = p.sim.as_ref().and_then(|s| s.ended.clone()) {
            p.notice = Some(format!("Game ended: {reason}"));
            p.leave();
        }
        return;
    }
    let bot = p.opts.bot;
    if let Ok(w) = windows.single() {
        p.touch_layout = p.touch_layout_for(Vec2::new(w.width(), w.height()));
    }
    let Some(sim) = p.sim.as_mut() else { return };
    let cam_h = sim.vm.frame.header.cam_height.max(100.0);
    let ui_wants_pointer = egui
        .ctx_mut()
        .map(|c| c.egui_wants_pointer_input())
        .unwrap_or(false);
    let input = if bot {
        input::bot(time.elapsed_secs(), sim.local as f32 * 1.7)
    } else if p.eat_input {
        mehfil_abi::Input::default()
    } else {
        input::gather(
            &keys,
            &mouse,
            &touches,
            windows.single().ok(),
            &gamepads,
            cam_h,
            ui_wants_pointer,
            &p.live,
            Some((&mut p.touch, &p.touch_layout, p.controls.touch.cast)),
        )
    };
    p.crosshair = None;
    if !bot && !p.touch_seen {
        if let Ok(w) = windows.single() {
            let px_per_world = w.height().max(1.0) / cam_h;
            let centre = Vec2::new(w.width(), w.height()) / 2.0;
            p.crosshair =
                Some(centre + Vec2::new(input.aim_x as f32, -(input.aim_y as f32)) * px_per_world);
        }
    }
    let Some(sim) = p.sim.as_mut() else { return };
    sim.update(input);
    sim.skills = sim.vm.skills(sim.local as u32);
    p.check_result();
    let over = p.sim.as_ref().is_some_and(|s| s.outcome.is_some());
    if over {
        // The end panel takes the pointer: back to the system cursor.
        p.crosshair = None;
    }
    // Not A: that is dash, and a player still mashing it would skip
    // straight past their score.
    if over && p.can_replay() && (keys.just_pressed(KeyCode::Enter) || pad_start) {
        p.replay();
        return;
    }
    let Some(sim) = p.sim.as_mut() else { return };
    if let Some(reason) = sim.ended.clone() {
        p.notice = Some(format!("Game ended: {reason}"));
        eprintln!("mehfil: game ended: {reason}");
        p.leave();
    }
}

fn parse_args() -> Opts {
    let mut o = Opts::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_default();
        match a.as_str() {
            "--name" => o.name = Some(val()),
            "--game" => o.game = Some(val()),
            "--solo" => o.solo = true,
            "--synctest" => {
                o.solo = true;
                o.synctest = true;
            }
            "--host" => o.host = Some(val().parse().unwrap_or(2)),
            "--join" => o.join = true,
            "--mode" => o.mode = val().parse().ok(),
            "--param" => o.param = val().parse().ok(),
            "--bot" => o.bot = true,
            "--log-net" => o.log_net = true,
            "--delay" => o.delay = val().parse().ok(),
            "--no-vsync" => o.no_vsync = true,
            "--quit-after" => o.quit_after = val().parse().ok(),
            "--policy" => {
                o.policy = match val().as_str() {
                    "best" => Some(Policy::Best),
                    "adaptive" => Some(Policy::Adaptive),
                    _ => Some(Policy::All),
                }
            }
            "-h" | "--help" => {
                println!(
                    "mehfil [--name N] [--game ID] [--solo|--synctest|--host PLAYERS|--join]\n       \
                     [--mode M] [--param P] [--policy all|best|adaptive] [--delay FRAMES]\n       \
                     [--bot] [--log-net] [--no-vsync] [--quit-after SECS]\n\n\
                     Env: MEHFIL_EXTENSIONS=dirs  MEHFIL_IMPAIR='iface:loss=30,delay=40;lo:loss=50'"
                );
                std::process::exit(0);
            }
            other => eprintln!("mehfil: ignoring unknown argument {other}"),
        }
    }
    o
}

/// Runs the platform until the window closes.
pub fn run() {
    run_with(|_| {});
}

/// Like [`run`], letting a platform shell (such as the Android app) add its
/// own systems before the app starts.
pub fn run_with(extra: impl FnOnce(&mut App)) {
    let opts = parse_args();
    let title = match &opts.name {
        Some(n) => format!("Mehfil · {n}"),
        None => "Mehfil".to_owned(),
    };
    let present_mode = if opts.no_vsync {
        PresentMode::AutoNoVsync
    } else {
        PresentMode::AutoVsync
    };
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title,
            present_mode,
            resolution: (1280, 800).into(),
            // Web: draw into the page's canvas and follow its size.
            canvas: Some("#mehfil".to_owned()),
            fit_canvas_to_parent: true,
            prevent_default_event_handling: true,
            ..default()
        }),
        ..default()
    }))
    .add_plugins(EguiPlugin::default())
    .insert_non_send(Platform::new(opts))
    .add_systems(Startup, (render::setup, ui::setup_style))
    .add_systems(
        Update,
        (
            capture_system,
            nav_system,
            net_system,
            play_system,
            cursor_system,
            render::draw,
        )
            .chain(),
    )
    .add_systems(EguiPrimaryContextPass, ui::ui_system);
    extra(&mut app);
    app.run();
}
