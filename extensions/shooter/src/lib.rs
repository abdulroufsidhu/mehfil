//! Top-down shooter: the first Mehfil extension.
//!
//! Modes (see `manifest.toml`):
//! * 0 — Horde: everyone together against waves of zombies. `param` caps how
//!   many zombies are alive at once (the stress-test knob).
//! * 1 — Team deathmatch.
//!
//! Everything that affects the simulation lives in [`State`]. The spatial grid
//! and render buffers are scratch space rebuilt from the state every time.

#![no_std]

use mehfil_abi::{
    DrawCmd, FrameHeader, InitConfig, Input, InputFrame, MAX_PLAYERS, Pcg32, TEXT_CAP, TextCmd,
    anchor, buttons, role, shape,
};

// ---------------------------------------------------------------- tuning

const DT: f32 = 1.0 / mehfil_abi::TICK_HZ as f32;
const HALF_W: f32 = 1500.0;
const HALF_H: f32 = 1000.0;

const PLAYER_R: f32 = 22.0;
const PLAYER_SPEED: f32 = 330.0;
const PLAYER_HP: i32 = 100;
const DASH_SPEED: f32 = 950.0;
const DASH_TICKS: u32 = 8;
const DASH_COOLDOWN: u32 = 50;
const FIRE_COOLDOWN: u32 = 7;
const RESPAWN_TICKS: u32 = 180;
const SPAWN_SHIELD: u32 = 90;

const BULLET_SPEED: f32 = 1150.0;
const BULLET_TTL: u32 = 60;
const BULLET_R: f32 = 5.0;
const BULLET_DMG_PLAYER: i32 = 20;
const BULLET_DMG_ZOMBIE: i32 = 15;
const MAX_BULLETS: usize = 1024;

const ZOMBIE_R: f32 = 14.0;
const ZOMBIE_HP: i32 = 30;
const ZOMBIE_DMG: i32 = 8;
const ZOMBIE_HIT_SHIELD: u32 = 20;
pub const MAX_ZOMBIES: usize = 4096;

#[allow(dead_code)] // the default branch everywhere below
const MODE_HORDE: u32 = 0;
const MODE_TDM: u32 = 1;
/// Horde with the zombie count held at `param`: the performance stress test.
const MODE_SWARM: u32 = 2;

/// Axis-aligned walls: (center x, center y, half w, half h).
const WALLS: [(f32, f32, f32, f32); 10] = [
    (0.0, HALF_H + 20.0, HALF_W + 40.0, 20.0),
    (0.0, -HALF_H - 20.0, HALF_W + 40.0, 20.0),
    (HALF_W + 20.0, 0.0, 20.0, HALF_H),
    (-HALF_W - 20.0, 0.0, 20.0, HALF_H),
    (0.0, 0.0, 90.0, 90.0),
    (-650.0, 420.0, 40.0, 220.0),
    (650.0, -420.0, 40.0, 220.0),
    (-650.0, -480.0, 200.0, 35.0),
    (650.0, 480.0, 200.0, 35.0),
    (0.0, 650.0, 260.0, 30.0),
];

// ---------------------------------------------------------------- state

#[repr(C)]
#[derive(Copy, Clone)]
struct Player {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    aim_x: f32,
    aim_y: f32,
    hp: i32,
    team: u32,
    alive: u32,
    respawn: u32,
    cooldown: u32,
    dash_cd: u32,
    dash_t: u32,
    shield: u32,
    kills: u32,
    deaths: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct Bullet {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    owner: u32,
    ttl: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct Zombie {
    x: f32,
    y: f32,
    speed: f32,
    hp: i32,
    flash: u32,
    _pad: u32,
}

#[repr(C)]
struct State {
    tick: u32,
    mode: u32,
    num_players: u32,
    param: u32,
    rng: Pcg32,
    players: [Player; MAX_PLAYERS],
    bullet_count: u32,
    zombie_count: u32,
    bullets: [Bullet; MAX_BULLETS],
    zombies: [Zombie; MAX_ZOMBIES],
    wave: u32,
    wave_left: u32,
    wave_pause: u32,
    zombie_kills: u32,
    team_score: [u32; 2],
}

const ZERO_PLAYER: Player = Player {
    x: 0.0,
    y: 0.0,
    vx: 0.0,
    vy: 0.0,
    aim_x: 0.0,
    aim_y: 0.0,
    hp: 0,
    team: 0,
    alive: 0,
    respawn: 0,
    cooldown: 0,
    dash_cd: 0,
    dash_t: 0,
    shield: 0,
    kills: 0,
    deaths: 0,
};
const ZERO_BULLET: Bullet = Bullet {
    x: 0.0,
    y: 0.0,
    vx: 0.0,
    vy: 0.0,
    owner: 0,
    ttl: 0,
};
const ZERO_ZOMBIE: Zombie = Zombie {
    x: 0.0,
    y: 0.0,
    speed: 0.0,
    hp: 0,
    flash: 0,
    _pad: 0,
};

static mut STATE: State = State {
    tick: 0,
    mode: 0,
    num_players: 0,
    param: 0,
    rng: Pcg32 { state: 0, inc: 0 },
    players: [ZERO_PLAYER; MAX_PLAYERS],
    bullet_count: 0,
    zombie_count: 0,
    bullets: [ZERO_BULLET; MAX_BULLETS],
    zombies: [ZERO_ZOMBIE; MAX_ZOMBIES],
    wave: 0,
    wave_left: 0,
    wave_pause: 0,
    zombie_kills: 0,
    team_score: [0; 2],
};

// ---------------------------------------------------------------- scratch

static mut CONFIG: InitConfig = InitConfig {
    seed: 0,
    num_players: 0,
    mode: 0,
    teams: [0; MAX_PLAYERS],
    param: 0,
    _pad: 0,
};
static mut INPUTS: InputFrame = InputFrame {
    inputs: [Input {
        move_x: 0,
        move_y: 0,
        buttons: 0,
        aim_x: 0,
        aim_y: 0,
    }; MAX_PLAYERS],
    connected: 0,
    _pad: 0,
};

const CELL: f32 = 32.0;
const GRID_W: usize = ((HALF_W * 2.0) / CELL) as usize + 2;
const GRID_H: usize = ((HALF_H * 2.0) / CELL) as usize + 2;
const CELLS: usize = GRID_W * GRID_H;

struct Grid {
    start: [u32; CELLS + 1],
    items: [u16; MAX_ZOMBIES],
    cell_of: [u32; MAX_ZOMBIES],
}

static mut GRID: Grid = Grid {
    start: [0; CELLS + 1],
    items: [0; MAX_ZOMBIES],
    cell_of: [0; MAX_ZOMBIES],
};

const MAX_SPRITES: usize = 10240;
const MAX_TEXTS: usize = 48;
static mut HEADER: FrameHeader = FrameHeader {
    cam_x: 0.0,
    cam_y: 0.0,
    cam_height: 0.0,
    clear: 0,
    sprites_ptr: 0,
    sprite_count: 0,
    texts_ptr: 0,
    text_count: 0,
};
static mut SPRITES: [DrawCmd; MAX_SPRITES] = [DrawCmd {
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
    rot: 0.0,
    color: 0,
    shape: 0,
    role: 0,
    layer: 0,
    _pad: 0,
    _pad2: 0,
}; MAX_SPRITES];
static mut TEXTS: [TextCmd; MAX_TEXTS] = [TextCmd {
    x: 0.0,
    y: 0.0,
    size: 0.0,
    color: 0,
    anchor: 0,
    _pad: 0,
    len: 0,
    text: [0; TEXT_CAP],
}; MAX_TEXTS];

fn state() -> &'static mut State {
    // SAFETY: the guest is single-threaded and the host never re-enters it.
    unsafe { &mut *(&raw mut STATE) }
}

// ---------------------------------------------------------------- host imports

#[link(wasm_import_module = "mehfil_mp")]
unsafe extern "C" {
    /// Writes the display name of player `handle` into `ptr`, returns its length.
    fn player_name(handle: u32, ptr: *mut u8, cap: u32) -> u32;
}

// ---------------------------------------------------------------- exports

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_abi() -> u32 {
    mehfil_abi::ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_config() -> u32 {
    (&raw const CONFIG) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_inputs() -> u32 {
    (&raw const INPUTS) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_state() -> u64 {
    let ptr = (&raw const STATE) as u64;
    (ptr << 32) | core::mem::size_of::<State>() as u64
}

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_init() {
    let cfg = unsafe { *(&raw const CONFIG) };
    let s = state();
    s.tick = 0;
    s.mode = cfg.mode;
    s.num_players = cfg.num_players.min(MAX_PLAYERS as u32);
    s.param = if cfg.param == 0 {
        300
    } else {
        cfg.param.min(MAX_ZOMBIES as u32)
    };
    s.rng = Pcg32::new(cfg.seed, 0x6d65_6866_696c);
    s.bullet_count = 0;
    s.zombie_count = 0;
    s.wave = 0;
    s.wave_left = 0;
    s.wave_pause = 90;
    s.zombie_kills = 0;
    s.team_score = [0; 2];
    for (i, p) in s.players.iter_mut().enumerate() {
        *p = ZERO_PLAYER;
        p.aim_x = 1.0;
        p.team = if s.mode != MODE_TDM {
            0
        } else {
            cfg.teams[i] as u32 & 1
        };
    }
    for i in 0..s.num_players as usize {
        spawn_player(s, i);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_step() {
    let frame = unsafe { *(&raw const INPUTS) };
    let s = state();
    s.tick = s.tick.wrapping_add(1);

    for i in 0..s.num_players as usize {
        let connected = frame.connected & (1 << i) != 0;
        step_player(
            s,
            i,
            if connected {
                frame.inputs[i]
            } else {
                Input::default()
            },
        );
    }
    step_bullets(s);
    if s.mode != MODE_TDM {
        step_waves(s);
        build_grid(s);
        step_zombies(s);
        bullets_vs_zombies(s);
    }
}

// ---------------------------------------------------------------- simulation

fn spawn_player(s: &mut State, i: usize) {
    let team = s.players[i].team;
    let (x, y) = if s.mode != MODE_TDM {
        let a = i as f32 * 0.8;
        (-120.0 + 60.0 * (i as f32 % 3.0), -200.0 + 50.0 * a)
    } else {
        let side = if team == 0 { -1.0 } else { 1.0 };
        (
            side * (HALF_W - 120.0),
            s.rng.range(-HALF_H + 150.0, HALF_H - 150.0),
        )
    };
    let p = &mut s.players[i];
    p.x = x;
    p.y = y;
    p.vx = 0.0;
    p.vy = 0.0;
    p.hp = PLAYER_HP;
    p.alive = 1;
    p.respawn = 0;
    p.shield = SPAWN_SHIELD;
    p.dash_t = 0;
}

fn step_player(s: &mut State, i: usize, input: Input) {
    if s.players[i].alive == 0 {
        let p = &mut s.players[i];
        if p.respawn > 0 {
            p.respawn -= 1;
        }
        if p.respawn == 0 {
            spawn_player(s, i);
        }
        return;
    }

    let p = &mut s.players[i];
    p.cooldown = p.cooldown.saturating_sub(1);
    p.dash_cd = p.dash_cd.saturating_sub(1);
    p.shield = p.shield.saturating_sub(1);

    let (mut mx, mut my) = (input.move_x as f32 / 127.0, input.move_y as f32 / 127.0);
    let len = sqrt(mx * mx + my * my);
    if len > 1.0 {
        mx /= len;
        my /= len;
    }

    let (ax, ay) = (input.aim_x as f32, input.aim_y as f32);
    let alen = sqrt(ax * ax + ay * ay);
    if alen > 1.0 {
        p.aim_x = ax / alen;
        p.aim_y = ay / alen;
    }

    if input.buttons & buttons::DASH != 0 && p.dash_cd == 0 && p.dash_t == 0 {
        p.dash_t = DASH_TICKS;
        p.dash_cd = DASH_COOLDOWN;
        let (dx, dy) = if len > 0.1 {
            (mx, my)
        } else {
            (p.aim_x, p.aim_y)
        };
        let dl = sqrt(dx * dx + dy * dy).max(0.001);
        p.vx = dx / dl * DASH_SPEED;
        p.vy = dy / dl * DASH_SPEED;
    }

    if p.dash_t > 0 {
        p.dash_t -= 1;
    } else {
        // Snappy acceleration: reach target velocity quickly, but not instantly.
        let k = 0.35;
        p.vx += (mx * PLAYER_SPEED - p.vx) * k;
        p.vy += (my * PLAYER_SPEED - p.vy) * k;
    }

    p.x += p.vx * DT;
    p.y += p.vy * DT;
    let (x, y) = push_out_of_walls(p.x, p.y, PLAYER_R);
    p.x = x;
    p.y = y;

    if input.buttons & buttons::FIRE != 0 && p.cooldown == 0 {
        p.cooldown = FIRE_COOLDOWN;
        let (bx, by) = (
            p.x + p.aim_x * (PLAYER_R + 6.0),
            p.y + p.aim_y * (PLAYER_R + 6.0),
        );
        let (vx, vy) = (p.aim_x * BULLET_SPEED, p.aim_y * BULLET_SPEED);
        if (s.bullet_count as usize) < MAX_BULLETS {
            s.bullets[s.bullet_count as usize] = Bullet {
                x: bx,
                y: by,
                vx,
                vy,
                owner: i as u32,
                ttl: BULLET_TTL,
            };
            s.bullet_count += 1;
        }
    }
}

fn step_bullets(s: &mut State) {
    let mut i = 0;
    while i < s.bullet_count as usize {
        let mut dead = false;
        {
            let b = &mut s.bullets[i];
            b.x += b.vx * DT;
            b.y += b.vy * DT;
            b.ttl = b.ttl.saturating_sub(1);
            if b.ttl == 0 || hits_wall(b.x, b.y, BULLET_R) {
                dead = true;
            }
        }
        if !dead && s.mode == MODE_TDM {
            let b = s.bullets[i];
            let shooter_team = s.players[b.owner as usize].team;
            for t in 0..s.num_players as usize {
                let p = &s.players[t];
                if p.alive == 0 || t as u32 == b.owner || p.team == shooter_team {
                    continue;
                }
                if dist2(p.x, p.y, b.x, b.y) < sq(PLAYER_R + BULLET_R) {
                    dead = true;
                    if p.shield == 0 {
                        damage_player(s, t, BULLET_DMG_PLAYER, Some(b.owner as usize));
                    }
                    break;
                }
            }
        }
        if dead {
            s.bullet_count -= 1;
            s.bullets[i] = s.bullets[s.bullet_count as usize];
        } else {
            i += 1;
        }
    }
}

fn damage_player(s: &mut State, t: usize, dmg: i32, by: Option<usize>) {
    let p = &mut s.players[t];
    p.hp -= dmg;
    if p.hp <= 0 {
        p.hp = 0;
        p.alive = 0;
        p.respawn = RESPAWN_TICKS;
        p.deaths += 1;
        if let Some(k) = by {
            s.players[k].kills += 1;
            let team = s.players[k].team as usize & 1;
            s.team_score[team] += 1;
        }
    }
}

fn step_waves(s: &mut State) {
    if s.mode == MODE_SWARM {
        s.wave = 1;
        s.wave_left = u32::MAX / 2;
    }
    if s.wave_left == 0 && s.zombie_count == 0 {
        if s.wave_pause > 0 {
            s.wave_pause -= 1;
            return;
        }
        s.wave += 1;
        let n = 20 + s.wave * s.wave * 15;
        s.wave_left = n.min(s.param * 3);
        s.wave_pause = 150;
    }
    // Trickle zombies in from the edges until the alive cap is reached.
    let mut budget = if s.mode == MODE_SWARM { 64 } else { 12 };
    while s.wave_left > 0 && s.zombie_count < s.param && budget > 0 {
        let edge = s.rng.next_u32() % 4;
        let t = s.rng.range(-1.0, 1.0);
        let (x, y) = match edge {
            0 => (t * (HALF_W - 40.0), HALF_H - 30.0),
            1 => (t * (HALF_W - 40.0), -HALF_H + 30.0),
            2 => (HALF_W - 30.0, t * (HALF_H - 40.0)),
            _ => (-HALF_W + 30.0, t * (HALF_H - 40.0)),
        };
        let speed = s.rng.range(95.0, 150.0) + s.wave as f32 * 3.0;
        s.zombies[s.zombie_count as usize] = Zombie {
            x,
            y,
            speed: speed.min(240.0),
            hp: ZOMBIE_HP,
            flash: 0,
            _pad: 0,
        };
        s.zombie_count += 1;
        s.wave_left -= 1;
        budget -= 1;
    }
}

fn cell_index(x: f32, y: f32) -> usize {
    let cx = ((x + HALF_W) / CELL) as i32;
    let cy = ((y + HALF_H) / CELL) as i32;
    let cx = cx.clamp(0, GRID_W as i32 - 1) as usize;
    let cy = cy.clamp(0, GRID_H as i32 - 1) as usize;
    cy * GRID_W + cx
}

/// Counting sort of zombies into grid cells.
fn build_grid(s: &State) {
    let g = unsafe { &mut *(&raw mut GRID) };
    g.start.fill(0);
    let n = s.zombie_count as usize;
    for i in 0..n {
        let c = cell_index(s.zombies[i].x, s.zombies[i].y);
        g.cell_of[i] = c as u32;
        g.start[c + 1] += 1;
    }
    for c in 0..CELLS {
        g.start[c + 1] += g.start[c];
    }
    // Place items, using start[c] as the write cursor of cell c.
    for i in 0..n {
        let c = g.cell_of[i] as usize;
        let slot = g.start[c];
        g.items[slot as usize] = i as u16;
        g.start[c] += 1;
    }
    // Shift back: after placement start[c] == original start[c+1].
    for c in (1..=CELLS).rev() {
        g.start[c] = g.start[c - 1];
    }
    g.start[0] = 0;
}

fn step_zombies(s: &mut State) {
    let g = unsafe { &*(&raw const GRID) };
    let n = s.zombie_count as usize;
    let np = s.num_players as usize;
    for i in 0..n {
        let (zx, zy, speed) = (s.zombies[i].x, s.zombies[i].y, s.zombies[i].speed);

        // Chase the nearest living player.
        let mut best = f32::MAX;
        let (mut tx, mut ty) = (zx, zy);
        for p in &s.players[..np] {
            if p.alive == 0 {
                continue;
            }
            let d = dist2(p.x, p.y, zx, zy);
            if d < best {
                best = d;
                tx = p.x;
                ty = p.y;
            }
        }
        let (mut dx, mut dy) = (tx - zx, ty - zy);
        let dl = sqrt(dx * dx + dy * dy);
        if dl > 0.5 {
            dx = dx / dl * speed;
            dy = dy / dl * speed;
        } else {
            dx = 0.0;
            dy = 0.0;
        }

        // Separation from neighbours in the 3x3 surrounding cells.
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        let c = g.cell_of[i] as usize;
        let (ccx, ccy) = ((c % GRID_W) as i32, (c / GRID_W) as i32);
        for oy in -1..=1 {
            let y = ccy + oy;
            if y < 0 || y >= GRID_H as i32 {
                continue;
            }
            for ox in -1..=1 {
                let x = ccx + ox;
                if x < 0 || x >= GRID_W as i32 {
                    continue;
                }
                let cell = y as usize * GRID_W + x as usize;
                for k in g.start[cell]..g.start[cell + 1] {
                    let j = g.items[k as usize] as usize;
                    if j == i {
                        continue;
                    }
                    let (ox, oy) = (zx - s.zombies[j].x, zy - s.zombies[j].y);
                    let d2 = ox * ox + oy * oy;
                    let r = ZOMBIE_R * 2.0;
                    if d2 < r * r && d2 > 0.0001 {
                        let d = sqrt(d2);
                        let push = (r - d) / d;
                        sx += ox * push;
                        sy += oy * push;
                    }
                }
            }
        }

        let z = &mut s.zombies[i];
        z.flash = z.flash.saturating_sub(1);
        let nx = zx + dx * DT + sx * 0.8;
        let ny = zy + dy * DT + sy * 0.8;
        let (nx, ny) = push_out_of_walls(nx, ny, ZOMBIE_R);
        z.x = nx;
        z.y = ny;

        // Bite.
        for t in 0..np {
            let p = &s.players[t];
            if p.alive == 1 && p.shield == 0 && dist2(p.x, p.y, nx, ny) < sq(PLAYER_R + ZOMBIE_R) {
                s.players[t].shield = ZOMBIE_HIT_SHIELD;
                damage_player(s, t, ZOMBIE_DMG, None);
            }
        }
    }
}

fn bullets_vs_zombies(s: &mut State) {
    let g = unsafe { &*(&raw const GRID) };
    let mut i = 0;
    while i < s.bullet_count as usize {
        let b = s.bullets[i];
        let mut hit = None;
        let c = cell_index(b.x, b.y);
        let (ccx, ccy) = ((c % GRID_W) as i32, (c / GRID_W) as i32);
        'search: for oy in -1..=1 {
            let y = ccy + oy;
            if y < 0 || y >= GRID_H as i32 {
                continue;
            }
            for ox in -1..=1 {
                let x = ccx + ox;
                if x < 0 || x >= GRID_W as i32 {
                    continue;
                }
                let cell = y as usize * GRID_W + x as usize;
                for k in g.start[cell]..g.start[cell + 1] {
                    let j = g.items[k as usize] as usize;
                    if s.zombies[j].hp > 0
                        && dist2(s.zombies[j].x, s.zombies[j].y, b.x, b.y) < sq(ZOMBIE_R + BULLET_R)
                    {
                        hit = Some(j);
                        break 'search;
                    }
                }
            }
        }
        if let Some(j) = hit {
            let z = &mut s.zombies[j];
            z.hp -= BULLET_DMG_ZOMBIE;
            z.flash = 6;
            // Knockback along the bullet direction.
            z.x += b.vx * 0.008;
            z.y += b.vy * 0.008;
            if z.hp <= 0 {
                s.players[b.owner as usize].kills += 1;
                s.zombie_kills += 1;
            }
            s.bullet_count -= 1;
            s.bullets[i] = s.bullets[s.bullet_count as usize];
        } else {
            i += 1;
        }
    }
    // Remove dead zombies (swap-remove; the grid is rebuilt next tick).
    let mut j = 0;
    while j < s.zombie_count as usize {
        if s.zombies[j].hp <= 0 {
            s.zombie_count -= 1;
            s.zombies[j] = s.zombies[s.zombie_count as usize];
        } else {
            j += 1;
        }
    }
}

// ---------------------------------------------------------------- geometry

fn sq(v: f32) -> f32 {
    v * v
}

fn dist2(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    sq(ax - bx) + sq(ay - by)
}

fn sqrt(v: f32) -> f32 {
    // Lowers to the wasm `f32.sqrt` instruction, which is exactly rounded.
    libm::sqrtf(v)
}

fn hits_wall(x: f32, y: f32, r: f32) -> bool {
    WALLS
        .iter()
        .any(|&(cx, cy, hw, hh)| (x - cx).abs() < hw + r && (y - cy).abs() < hh + r)
}

/// Resolve a circle against every wall by pushing it out along the shallowest axis.
fn push_out_of_walls(mut x: f32, mut y: f32, r: f32) -> (f32, f32) {
    for &(cx, cy, hw, hh) in WALLS.iter() {
        let dx = x - cx;
        let dy = y - cy;
        let px = hw + r - dx.abs();
        let py = hh + r - dy.abs();
        if px > 0.0 && py > 0.0 {
            if px < py {
                x += if dx < 0.0 { -px } else { px };
            } else {
                y += if dy < 0.0 { -py } else { py };
            }
        }
    }
    (x, y)
}

// ---------------------------------------------------------------- rendering

struct Out {
    sprites: &'static mut [DrawCmd; MAX_SPRITES],
    texts: &'static mut [TextCmd; MAX_TEXTS],
    ns: usize,
    nt: usize,
    view: (f32, f32, f32, f32),
}

impl Out {
    fn visible(&self, x: f32, y: f32, r: f32) -> bool {
        let (cx, cy, hw, hh) = self.view;
        (x - cx).abs() < hw + r && (y - cy).abs() < hh + r
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        shape: u8,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rot: f32,
        color: u32,
        role: u8,
        layer: u8,
    ) {
        if self.ns < MAX_SPRITES {
            self.sprites[self.ns] = DrawCmd {
                x,
                y,
                w,
                h,
                rot,
                color,
                shape,
                role,
                layer,
                _pad: 0,
                _pad2: 0,
            };
            self.ns += 1;
        }
    }

    fn text(&mut self, anchor: u8, x: f32, y: f32, size: f32, color: u32, parts: &[&[u8]]) {
        if self.nt >= MAX_TEXTS {
            return;
        }
        let t = &mut self.texts[self.nt];
        let mut len = 0;
        for part in parts {
            for &b in part.iter() {
                if len < TEXT_CAP {
                    t.text[len] = b;
                    len += 1;
                }
            }
        }
        t.x = x;
        t.y = y;
        t.size = size;
        t.color = color;
        t.anchor = anchor;
        t.len = len as u16;
        self.nt += 1;
    }
}

/// Formats `v` into `buf`, returning the digits.
fn num(buf: &mut [u8; 10], mut v: u32) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 || i == 0 {
            break;
        }
    }
    &buf[i..]
}

const WHITE: u32 = 0xf1f5f9ff;
const DIM: u32 = 0x94a3b8ff;

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_render(local: u32) -> u32 {
    let s = state();
    let local = local as usize;
    let me = if local < s.num_players as usize {
        Some(&s.players[local])
    } else {
        None
    };
    let (cam_x, cam_y) = me.map(|p| (p.x, p.y)).unwrap_or((0.0, 0.0));
    let my_team = me.map(|p| p.team).unwrap_or(u32::MAX);
    let cam_h = 1000.0;

    let mut out = Out {
        sprites: unsafe { &mut *(&raw mut SPRITES) },
        texts: unsafe { &mut *(&raw mut TEXTS) },
        ns: 0,
        nt: 0,
        // Generous horizontal cull so ultra-wide screens still see everything.
        view: (cam_x, cam_y, cam_h * 1.3, cam_h * 0.55),
    };

    // Floor tiles give a sense of motion.
    out.push(
        shape::RECT,
        0.0,
        0.0,
        HALF_W * 2.0,
        HALF_H * 2.0,
        0.0,
        0x1b1f29ff,
        role::NONE,
        0,
    );
    for &(cx, cy, hw, hh) in WALLS.iter() {
        if out.visible(cx, cy, hw.max(hh)) {
            out.push(
                shape::RECT,
                cx,
                cy,
                hw * 2.0,
                hh * 2.0,
                0.0,
                0x3a4152ff,
                role::NONE,
                1,
            );
        }
    }

    for z in &s.zombies[..s.zombie_count as usize] {
        if out.visible(z.x, z.y, ZOMBIE_R) {
            let color = if z.flash > 0 { 0xffffffff } else { 0x4d5c3fff };
            out.push(
                shape::CIRCLE,
                z.x,
                z.y,
                ZOMBIE_R * 2.0,
                ZOMBIE_R * 2.0,
                0.0,
                color,
                role::ENEMY,
                3,
            );
        }
    }

    for b in &s.bullets[..s.bullet_count as usize] {
        if out.visible(b.x, b.y, BULLET_R) {
            let friendly = s.players[b.owner as usize].team == my_team;
            let color = if friendly { 0xfde68aff } else { 0xfca5a5ff };
            out.push(
                shape::CIRCLE,
                b.x,
                b.y,
                BULLET_R * 2.0,
                BULLET_R * 2.0,
                0.0,
                color,
                role::NONE,
                5,
            );
        }
    }

    let mut name = [0u8; 24];
    for (i, p) in s.players[..s.num_players as usize].iter().enumerate() {
        if p.alive == 0 || !out.visible(p.x, p.y, PLAYER_R + 60.0) {
            continue;
        }
        let r = if i == local {
            role::SELF
        } else if p.team == my_team {
            role::TEAM
        } else {
            role::ENEMY
        };
        let blink = p.shield > 0 && (s.tick / 4) % 2 == 0;
        let fill = if blink { 0x475569ff } else { 0x262c3aff };
        let rot = libm::atan2f(p.aim_y, p.aim_x);
        out.push(
            shape::CIRCLE,
            p.x,
            p.y,
            PLAYER_R * 2.0,
            PLAYER_R * 2.0,
            0.0,
            fill,
            r,
            6,
        );
        // Gun barrel.
        out.push(
            shape::RECT,
            p.x + p.aim_x * (PLAYER_R + 2.0),
            p.y + p.aim_y * (PLAYER_R + 2.0),
            18.0,
            8.0,
            rot,
            0xcbd5e1ff,
            role::NONE,
            7,
        );
        // Health bar.
        let frac = p.hp as f32 / PLAYER_HP as f32;
        out.push(
            shape::RECT,
            p.x,
            p.y + PLAYER_R + 12.0,
            44.0,
            6.0,
            0.0,
            0x00000099,
            role::NONE,
            8,
        );
        out.push(
            shape::RECT,
            p.x - 22.0 + 22.0 * frac,
            p.y + PLAYER_R + 12.0,
            44.0 * frac,
            6.0,
            0.0,
            if frac > 0.35 { 0x4ade80ff } else { 0xf87171ff },
            role::NONE,
            9,
        );
        if i != local {
            let n = unsafe { player_name(i as u32, name.as_mut_ptr(), name.len() as u32) } as usize;
            out.text(
                anchor::WORLD,
                p.x,
                p.y + PLAYER_R + 30.0,
                16.0,
                DIM,
                &[&name[..n.min(name.len())]],
            );
        }
    }

    // HUD.
    let (mut a, mut b, mut c) = ([0u8; 10], [0u8; 10], [0u8; 10]);
    if let Some(p) = me {
        if p.alive == 1 {
            out.text(
                anchor::TOP_LEFT,
                0.0,
                0.0,
                26.0,
                WHITE,
                &[b"HP ", num(&mut a, p.hp as u32)],
            );
        } else {
            let secs = p.respawn / mehfil_abi::TICK_HZ + 1;
            out.text(
                anchor::CENTER,
                0.0,
                0.0,
                34.0,
                WHITE,
                &[b"Respawning in ", num(&mut a, secs)],
            );
        }
        out.text(
            anchor::TOP_RIGHT,
            0.0,
            0.0,
            22.0,
            DIM,
            &[
                b"Kills ",
                num(&mut b, p.kills),
                b"  Deaths ",
                num(&mut c, p.deaths),
            ],
        );
    }
    let (mut d, mut e) = ([0u8; 10], [0u8; 10]);
    if s.mode != MODE_TDM {
        out.text(
            anchor::TOP_CENTER,
            0.0,
            0.0,
            24.0,
            WHITE,
            &if s.mode == MODE_SWARM {
                [
                    b"Swarm".as_slice(),
                    b"   Zombies ",
                    num(&mut e, s.zombie_count),
                    b"",
                ]
            } else {
                [
                    b"Wave ".as_slice(),
                    num(&mut d, s.wave),
                    b"   Zombies ",
                    num(&mut e, s.zombie_count + s.wave_left),
                ]
            },
        );
    } else {
        let mine = if my_team == 1 { 1 } else { 0 };
        out.text(
            anchor::TOP_CENTER,
            0.0,
            0.0,
            26.0,
            WHITE,
            &[
                b"Us ",
                num(&mut d, s.team_score[mine]),
                b"  -  ",
                num(&mut e, s.team_score[1 - mine]),
                b" Them",
            ],
        );
    }

    let h = unsafe { &mut *(&raw mut HEADER) };
    *h = FrameHeader {
        cam_x,
        cam_y,
        cam_height: cam_h,
        clear: 0x0f1117ff,
        sprites_ptr: out.sprites.as_ptr() as u32,
        sprite_count: out.ns as u32,
        texts_ptr: out.texts.as_ptr() as u32,
        text_count: out.nt as u32,
    };
    h as *const FrameHeader as u32
}

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
