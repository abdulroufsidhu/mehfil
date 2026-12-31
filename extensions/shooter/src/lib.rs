//! Top-down shooter: the first Mehfil extension.
//!
//! Modes (see `manifest.toml`):
//! * 0 — Horde: everyone together against waves of zombies. `param` caps how
//!   many are alive at once. Six kinds of zombie join as the waves go on.
//! * 1 — Team deathmatch: first team to [`TDM_SCORE_LIMIT`] kills wins.
//! * 2 — Swarm: Horde with plain zombies held at `param`, endless lives and
//!   no power-ups. The performance stress test.
//!
//! Every player has four skills (dash, grenade, shockwave, adrenaline) with
//! cooldowns, reported to the platform through `mehfil_skills`, and a gun:
//! a pistol, or a better weapon picked up with limited ammo. Horde gives
//! everyone [`START_LIVES`] lives; the match ends when nobody has any left.
//! Scores go to the platform through `mehfil_result`.
//!
//! Everything that affects the simulation lives in [`State`]. The spatial grid
//! and render buffers are scratch space rebuilt from the state every time.

#![no_std]

use mehfil_abi::{
    DrawCmd, FrameHeader, InitConfig, Input, InputFrame, MAX_PLAYERS, MAX_SKILLS, MatchResult,
    Pcg32, Skill, SkillBar, TEXT_CAP, TextCmd, anchor, buttons, role, shape,
};

// ---------------------------------------------------------------- tuning

const DT: f32 = 1.0 / mehfil_abi::TICK_HZ as f32;
const HALF_W: f32 = 1500.0;
const HALF_H: f32 = 1000.0;

const PLAYER_R: f32 = 22.0;
const PLAYER_SPEED: f32 = 330.0;
const PLAYER_HP: i32 = 100;
const RESPAWN_TICKS: u32 = 180;
const SPAWN_SHIELD: u32 = 90;
/// After a bite, this long before the next one can land.
const BITE_GRACE: u32 = 20;
/// Health comes back one point every [`REGEN_EVERY`] ticks once the player
/// has gone this long unhurt.
const REGEN_DELAY: u32 = 180;
const REGEN_EVERY: u32 = 10;
/// Speed while webbed.
const SLOW_FACTOR: f32 = 0.55;

// Skills.
const DASH_SPEED: f32 = 950.0;
/// Dashing also makes the player untouchable for its duration.
const DASH_TICKS: u32 = 9;
const DASH_COOLDOWN: u32 = 50;
const GRENADE_COOLDOWN: u32 = 6 * 60;
const GRENADE_FLIGHT: u32 = 36;
const GRENADE_R: f32 = 150.0;
const GRENADE_DMG: i32 = 90;
const NOVA_COOLDOWN: u32 = 10 * 60;
const NOVA_R: f32 = 250.0;
const NOVA_STUN: u32 = 80;
const NOVA_DMG: i32 = 10;
const ADREN_COOLDOWN: u32 = 15 * 60;
const ADREN_HEAL: i32 = 35;
const ADREN_TICKS: u32 = 4 * 60;

const BULLET_R: f32 = 5.0;
const MAX_BULLETS: usize = 1024;
/// Owner of zombies' projectiles.
const ENEMY: u32 = u32::MAX;
/// No player.
const NOBODY: u32 = u32::MAX;

mod shot {
    pub const BULLET: u32 = 0;
    pub const ROCKET: u32 = 1;
    pub const GRENADE: u32 = 2;
    pub const SPIT: u32 = 3;
    pub const WEB: u32 = 4;
}

// Weapons.
struct WeaponSpec {
    name: &'static [u8],
    cooldown: u32,
    dmg: i32,
    pellets: u32,
    /// Total fan of a multi-pellet shot, in radians.
    spread: f32,
    /// Random wobble of each shot, in radians.
    jitter: f32,
    speed: f32,
    ttl: u32,
    /// Enemies a bullet passes through before it stops.
    pierce: u32,
    rocket: bool,
    /// Shots in a pickup; 0 is unlimited.
    ammo: u32,
    color: u32,
}

mod weapon {
    pub const PISTOL: u32 = 0;
    pub const SMG: u32 = 1;
    pub const SHOTGUN: u32 = 2;
    pub const RAIL: u32 = 3;
    pub const LAUNCHER: u32 = 4;
}

const WEAPONS: [WeaponSpec; 5] = [
    WeaponSpec {
        name: b"Pistol",
        cooldown: 8,
        dmg: 18,
        pellets: 1,
        spread: 0.0,
        jitter: 0.0,
        speed: 1150.0,
        ttl: 55,
        pierce: 0,
        rocket: false,
        ammo: 0,
        color: 0xcbd5e1ff,
    },
    WeaponSpec {
        name: b"SMG",
        cooldown: 3,
        dmg: 11,
        pellets: 1,
        spread: 0.0,
        jitter: 0.09,
        speed: 1200.0,
        ttl: 50,
        pierce: 0,
        rocket: false,
        ammo: 260,
        color: 0xfacc15ff,
    },
    WeaponSpec {
        name: b"Shotgun",
        cooldown: 26,
        dmg: 15,
        pellets: 7,
        spread: 0.55,
        jitter: 0.03,
        speed: 1000.0,
        ttl: 24,
        pierce: 0,
        rocket: false,
        ammo: 40,
        color: 0xfb923cff,
    },
    WeaponSpec {
        name: b"Railgun",
        cooldown: 30,
        dmg: 70,
        pellets: 1,
        spread: 0.0,
        jitter: 0.0,
        speed: 2200.0,
        ttl: 40,
        pierce: 12,
        rocket: false,
        ammo: 26,
        color: 0x38bdf8ff,
    },
    WeaponSpec {
        name: b"Launcher",
        cooldown: 42,
        dmg: 0,
        pellets: 1,
        spread: 0.0,
        jitter: 0.0,
        speed: 760.0,
        ttl: 70,
        pierce: 0,
        rocket: true,
        ammo: 14,
        color: 0xf87171ff,
    },
];
const ROCKET_R: f32 = 140.0;
const ROCKET_DMG: i32 = 75;
/// In Team deathmatch, how hard explosions hit players.
const BLAST_PLAYER_DMG: i32 = 45;

// Enemies.
struct EnemySpec {
    r: f32,
    hp: i32,
    speed_lo: f32,
    speed_hi: f32,
    /// Damage of a bite; 0 for kinds that do not bite.
    bite: i32,
    points: u32,
    color: u32,
    /// First wave it appears in.
    from_wave: u32,
    weight: u32,
}

mod enemy {
    pub const WALKER: u32 = 0;
    /// Fast and fragile.
    #[allow(dead_code)] // picked by weight from `ENEMIES`
    pub const RUNNER: u32 = 1;
    /// Slow, huge and tough; shrugs off knockback.
    pub const BRUTE: u32 = 2;
    /// Keeps its distance and spits acid.
    pub const SPITTER: u32 = 3;
    /// Explodes near players, or when killed, hurting everything around.
    pub const BOOMER: u32 = 4;
    /// Keeps its distance and shoots webs that slow players down.
    pub const WEBBER: u32 = 5;
}

const ENEMIES: [EnemySpec; 6] = [
    EnemySpec {
        r: 14.0,
        hp: 30,
        speed_lo: 70.0,
        speed_hi: 100.0,
        bite: 8,
        points: 10,
        color: 0x4d5c3fff,
        from_wave: 1,
        weight: 60,
    },
    EnemySpec {
        r: 11.0,
        hp: 14,
        speed_lo: 185.0,
        speed_hi: 215.0,
        bite: 5,
        points: 15,
        color: 0x9a9b3cff,
        from_wave: 2,
        weight: 22,
    },
    EnemySpec {
        r: 24.0,
        hp: 240,
        speed_lo: 50.0,
        speed_hi: 58.0,
        bite: 22,
        points: 60,
        color: 0x5b4166ff,
        from_wave: 3,
        weight: 8,
    },
    EnemySpec {
        r: 13.0,
        hp: 24,
        speed_lo: 72.0,
        speed_hi: 82.0,
        bite: 6,
        points: 25,
        color: 0x2f7a5cff,
        from_wave: 3,
        weight: 10,
    },
    EnemySpec {
        r: 18.0,
        hp: 36,
        speed_lo: 88.0,
        speed_hi: 96.0,
        bite: 0,
        points: 20,
        color: 0x9a5b2bff,
        from_wave: 4,
        weight: 8,
    },
    EnemySpec {
        r: 14.0,
        hp: 32,
        speed_lo: 70.0,
        speed_hi: 80.0,
        bite: 6,
        points: 25,
        color: 0x7c8aa5ff,
        from_wave: 5,
        weight: 7,
    },
];
pub const MAX_ZOMBIES: usize = 4096;
/// Spitters and webbers hang back between these distances and shoot from
/// up to [`RANGED_REACH`].
const RANGED_NEAR: f32 = 300.0;
const RANGED_FAR: f32 = 460.0;
const RANGED_REACH: f32 = 650.0;
const SPIT_SPEED: f32 = 430.0;
const SPIT_DMG: i32 = 10;
const SPIT_EVERY: u32 = 150;
const WEB_SPEED: f32 = 380.0;
const WEB_DMG: i32 = 4;
const WEB_EVERY: u32 = 240;
const WEB_SLOW: u32 = 150;
const ENEMY_SHOT_TTL: u32 = 110;
const BOOMER_TRIGGER: f32 = 80.0;
const BOOMER_FUSE: u32 = 40;
const BOOMER_R: f32 = 150.0;
const BOOMER_ZOMBIE_DMG: i32 = 60;
const BOOMER_PLAYER_DMG: i32 = 30;
/// `fuse` of a boomer that has already gone off.
const BLOWN: u32 = u32::MAX;
/// Zombies never appear closer than this to a player.
const SPAWN_CLEARANCE: f32 = 650.0;

const MODE_HORDE: u32 = 0;
const MODE_TDM: u32 = 1;
/// Horde with the zombie count held at `param`: the performance stress test.
const MODE_SWARM: u32 = 2;

// Lives, scoring and the end of a match.
const START_LIVES: u32 = 3;
const MAX_LIVES: u32 = 9;
const TDM_SCORE_LIMIT: u32 = 25;
/// Kills less than this many ticks apart extend a combo.
const COMBO_WINDOW: u32 = 120;
/// Every this many kills in one combo add one to the multiplier.
const COMBO_STEP: u32 = 10;
const COMBO_MAX_MULT: u32 = 5;
const KILL_POINTS: u32 = 100;
/// Times the wave number, to everyone still in when a wave is cleared.
const WAVE_BONUS: u32 = 50;
/// The end is reported only once it has held this long, so an ending that
/// rollback takes back is never recorded.
const OVER_SETTLE: u32 = 30;

// Power-ups and weapon pickups.
const PICKUP_R: f32 = 16.0;
const PICKUP_TTL: u32 = 15 * 60;
const PICKUP_EVERY: u32 = 10 * 60;
const PICKUP_DROP_CHANCE: f32 = 0.035;
const MAX_PICKUPS: usize = 6;
const POWER_TICKS: u32 = 8 * 60;
const SHIELD_TICKS: u32 = 6 * 60;
const MEDKIT_HP: i32 = 50;
const SPEED_BOOST: f32 = 1.45;
/// Spread shot fans out by this angle on each side.
const SPREAD_ANGLE: f32 = 0.2;
const TOAST_TICKS: u32 = 75;

mod power {
    pub const MEDKIT: u32 = 0;
    pub const RAPID: u32 = 1;
    pub const SPREAD: u32 = 2;
    pub const SPEED: u32 = 3;
    pub const SHIELD: u32 = 4;
    pub const LIFE: u32 = 5;
    /// Weapon pickups: `GUN + weapon` for every weapon but the pistol.
    pub const GUN: u32 = 5;
    pub const COUNT: usize = 10;
}
const POWER_NAMES: [&[u8]; power::COUNT] = [
    b"Medkit",
    b"Rapid fire",
    b"Spread shot",
    b"Speed",
    b"Shield",
    b"Extra life",
    b"SMG",
    b"Shotgun",
    b"Railgun",
    b"Launcher",
];
const POWER_ICONS: [&[u8]; power::COUNT] = [
    b"+", b"R", b"S", b">", b"O", b"1UP", b"SMG", b"SG", b"RG", b"RL",
];
const POWER_COLORS: [u32; power::COUNT] = [
    0x4ade80ff, 0xfacc15ff, 0xfb923cff, 0x22d3eeff, 0xa78bfaff, 0xf472b6ff, 0xfde047ff, 0xfdba74ff,
    0x7dd3fcff, 0xfca5a5ff,
];

const FX_BLAST: u32 = 0xfb923cff;
const FX_NOVA: u32 = 0x22d3eeff;
const MAX_FX: usize = 32;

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
    /// Short protection after spawning or a bite.
    shield: u32,
    kills: u32,
    deaths: u32,
    /// Lives left, counting the current one (Horde only).
    lives: u32,
    score: u32,
    combo: u32,
    combo_t: u32,
    rapid_t: u32,
    spread_t: u32,
    speed_t: u32,
    /// The shield power-up.
    bubble_t: u32,
    toast_kind: u32,
    toast_t: u32,
    weapon: u32,
    ammo: u32,
    grenade_cd: u32,
    nova_cd: u32,
    adren_cd: u32,
    adren_t: u32,
    /// Webbed: slower until this runs out.
    slow_t: u32,
    /// Ticks since last hurt, for health regeneration.
    hurt_t: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct Pickup {
    x: f32,
    y: f32,
    kind: u32,
    ttl: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct Bullet {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    /// Player index, or [`ENEMY`].
    owner: u32,
    ttl: u32,
    dmg: i32,
    kind: u32,
    pierce: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct Zombie {
    x: f32,
    y: f32,
    speed: f32,
    hp: i32,
    flash: u32,
    kind: u32,
    /// Ranged kinds: ticks until the next shot.
    cd: u32,
    /// Stunned by a shockwave: no moving or biting.
    stun: u32,
    /// The player who last hurt it, credited with the kill.
    last_hit: u32,
    /// Boomers: counting down to the blast, or [`BLOWN`].
    fuse: u32,
    /// Where it is heading: the target, or a wall corner on the way round.
    goal_x: f32,
    goal_y: f32,
    /// 1 while `goal` is a detour round a wall.
    detour: u32,
}

/// A short-lived visual effect: an expanding ring.
#[repr(C)]
#[derive(Copy, Clone)]
struct Fx {
    x: f32,
    y: f32,
    r: f32,
    t: u32,
    life: u32,
    color: u32,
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
    spawn_t: u32,
    zombie_kills: u32,
    team_score: [u32; 2],
    pickups: [Pickup; MAX_PICKUPS],
    pickup_count: u32,
    pickup_timer: u32,
    /// 1 once the match has ended; the simulation then holds still.
    over: u32,
    over_tick: u32,
    /// Winning team in Team deathmatch.
    winner: u32,
    /// Shows "Wave n cleared" while above zero.
    banner_t: u32,
    banner_bonus: u32,
    fx: [Fx; MAX_FX],
    fx_next: u32,
}

// All-zero is a valid empty value of every type here.
const ZERO_PLAYER: Player = unsafe { core::mem::zeroed() };

static mut STATE: State = unsafe { core::mem::zeroed() };

// ---------------------------------------------------------------- scratch

static mut CONFIG: InitConfig = unsafe { core::mem::zeroed() };
static mut INPUTS: InputFrame = unsafe { core::mem::zeroed() };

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
static mut HEADER: FrameHeader = unsafe { core::mem::zeroed() };
static mut SPRITES: [DrawCmd; MAX_SPRITES] = unsafe { core::mem::zeroed() };
static mut TEXTS: [TextCmd; MAX_TEXTS] = unsafe { core::mem::zeroed() };
static mut RESULT: MatchResult = unsafe { core::mem::zeroed() };
static mut SKILLS: SkillBar = unsafe { core::mem::zeroed() };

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
    // Start from all zeros, so nothing from an earlier match survives.
    unsafe { core::ptr::write_bytes(s as *mut State, 0, 1) };
    s.mode = cfg.mode;
    s.num_players = cfg.num_players.min(MAX_PLAYERS as u32);
    s.param = if cfg.param == 0 {
        300
    } else {
        cfg.param.min(MAX_ZOMBIES as u32)
    };
    s.rng = Pcg32::new(cfg.seed, 0x6d65_6866_696c);
    s.wave_pause = 90;
    let lives = if s.mode == MODE_HORDE { START_LIVES } else { 0 };
    for (i, p) in s.players.iter_mut().enumerate() {
        *p = ZERO_PLAYER;
        p.lives = lives;
        p.aim_x = 1.0;
        p.weapon = weapon::PISTOL;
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
    if s.over != 0 {
        return;
    }
    s.banner_t = s.banner_t.saturating_sub(1);
    for fx in s.fx.iter_mut() {
        fx.t = fx.t.saturating_sub(1);
    }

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
        reap(s);
    }
    if s.mode != MODE_SWARM {
        step_pickups(s);
    }
    check_over(s);
}

// ---------------------------------------------------------------- rules

/// Whether lives run out in this mode.
fn limited_lives(s: &State) -> bool {
    s.mode == MODE_HORDE
}

/// Dead with no lives left: watching until the match ends.
fn is_out(s: &State, p: &Player) -> bool {
    limited_lives(s) && p.alive == 0 && p.lives == 0
}

fn check_over(s: &mut State) {
    let n = s.num_players as usize;
    let ended = match s.mode {
        MODE_TDM => {
            if s.team_score[0] >= TDM_SCORE_LIMIT {
                s.winner = 0;
                true
            } else if s.team_score[1] >= TDM_SCORE_LIMIT {
                s.winner = 1;
                true
            } else {
                false
            }
        }
        MODE_HORDE => n > 0 && s.players[..n].iter().all(|p| is_out(s, p)),
        _ => false,
    };
    if ended {
        s.over = 1;
        s.over_tick = s.tick;
    }
}

/// Points for a kill by player `k`, multiplied by their combo.
fn award_kill(s: &mut State, k: usize, base: u32) {
    let p = &mut s.players[k];
    p.combo = if p.combo_t > 0 { p.combo + 1 } else { 1 };
    p.combo_t = COMBO_WINDOW;
    p.score = p.score.saturating_add(base * combo_mult(p.combo));
}

fn combo_mult(combo: u32) -> u32 {
    (1 + combo / COMBO_STEP).min(COMBO_MAX_MULT)
}

fn add_fx(s: &mut State, x: f32, y: f32, r: f32, life: u32, color: u32) {
    let i = s.fx_next as usize % MAX_FX;
    s.fx[i] = Fx {
        x,
        y,
        r,
        t: life,
        life,
        color,
    };
    s.fx_next = s.fx_next.wrapping_add(1);
}

// ---------------------------------------------------------------- players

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
    p.slow_t = 0;
    p.hurt_t = 0;
}

fn step_player(s: &mut State, i: usize, input: Input) {
    s.players[i].toast_t = s.players[i].toast_t.saturating_sub(1);
    if s.players[i].alive == 0 {
        if is_out(s, &s.players[i]) {
            return;
        }
        let p = &mut s.players[i];
        if p.respawn > 0 {
            p.respawn -= 1;
        }
        if p.respawn == 0 {
            spawn_player(s, i);
        }
        return;
    }

    let tick = s.tick;
    let p = &mut s.players[i];
    for t in [
        &mut p.cooldown,
        &mut p.dash_cd,
        &mut p.shield,
        &mut p.bubble_t,
        &mut p.rapid_t,
        &mut p.spread_t,
        &mut p.speed_t,
        &mut p.combo_t,
        &mut p.grenade_cd,
        &mut p.nova_cd,
        &mut p.adren_cd,
        &mut p.adren_t,
        &mut p.slow_t,
    ] {
        *t = t.saturating_sub(1);
    }
    p.hurt_t = p.hurt_t.saturating_add(1);
    if p.hurt_t > REGEN_DELAY && tick % REGEN_EVERY == 0 && p.hp < PLAYER_HP {
        p.hp += 1;
    }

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

    let slow = if p.slow_t > 0 { SLOW_FACTOR } else { 1.0 };
    let held = input.buttons;
    if held & buttons::DASH != 0 && p.dash_cd == 0 && p.dash_t == 0 {
        p.dash_t = DASH_TICKS;
        p.dash_cd = DASH_COOLDOWN;
        let (dx, dy) = if len > 0.1 {
            (mx, my)
        } else {
            (p.aim_x, p.aim_y)
        };
        let dl = sqrt(dx * dx + dy * dy).max(0.001);
        p.vx = dx / dl * DASH_SPEED * slow.max(0.75);
        p.vy = dy / dl * DASH_SPEED * slow.max(0.75);
    }

    if p.dash_t > 0 {
        p.dash_t -= 1;
    } else {
        // Snappy acceleration: reach target velocity quickly, but not instantly.
        let k = 0.35;
        let mut speed = PLAYER_SPEED * slow;
        if p.speed_t > 0 {
            speed *= SPEED_BOOST;
        }
        p.vx += (mx * speed - p.vx) * k;
        p.vy += (my * speed - p.vy) * k;
    }

    p.x += p.vx * DT;
    p.y += p.vy * DT;
    let (x, y) = push_out_of_walls(p.x, p.y, PLAYER_R);
    p.x = x;
    p.y = y;

    if held & buttons::SKILL_2 != 0 && p.grenade_cd == 0 {
        p.grenade_cd = GRENADE_COOLDOWN;
        throw_grenade(s, i, ax, ay, alen);
    }
    if held & buttons::SKILL_3 != 0 && s.players[i].nova_cd == 0 {
        s.players[i].nova_cd = NOVA_COOLDOWN;
        shockwave(s, i);
    }
    let p = &mut s.players[i];
    if held & buttons::SKILL_4 != 0 && p.adren_cd == 0 {
        p.adren_cd = ADREN_COOLDOWN;
        p.adren_t = ADREN_TICKS;
        p.hp = (p.hp + ADREN_HEAL).min(PLAYER_HP);
        p.speed_t = p.speed_t.max(ADREN_TICKS);
        p.slow_t = 0;
    }
    if held & buttons::FIRE != 0 && s.players[i].cooldown == 0 {
        fire_weapon(s, i);
    }
}

fn fire_weapon(s: &mut State, i: usize) {
    let p = s.players[i];
    let w = &WEAPONS[p.weapon as usize % WEAPONS.len()];
    s.players[i].cooldown = if p.rapid_t > 0 {
        (w.cooldown / 2).max(2)
    } else {
        w.cooldown
    };
    let base = libm::atan2f(p.aim_y, p.aim_x);
    let kind = if w.rocket { shot::ROCKET } else { shot::BULLET };
    for k in 0..w.pellets {
        let mut a = base;
        if w.pellets > 1 {
            a += w.spread * (k as f32 / (w.pellets - 1) as f32 - 0.5);
        }
        if w.jitter > 0.0 {
            a += s.rng.range(-w.jitter, w.jitter);
        }
        shoot(s, i, a, w, kind);
    }
    if p.spread_t > 0 && w.pellets == 1 && !w.rocket {
        shoot(s, i, base - SPREAD_ANGLE, w, kind);
        shoot(s, i, base + SPREAD_ANGLE, w, kind);
    }
    if w.ammo > 0 {
        let p = &mut s.players[i];
        p.ammo = p.ammo.saturating_sub(1);
        if p.ammo == 0 {
            p.weapon = weapon::PISTOL;
        }
    }
}

fn shoot(s: &mut State, owner: usize, angle: f32, w: &WeaponSpec, kind: u32) {
    let (dx, dy) = (libm::cosf(angle), libm::sinf(angle));
    let p = &s.players[owner];
    push_bullet(
        s,
        Bullet {
            x: p.x + dx * (PLAYER_R + 6.0),
            y: p.y + dy * (PLAYER_R + 6.0),
            vx: dx * w.speed,
            vy: dy * w.speed,
            owner: owner as u32,
            ttl: w.ttl,
            dmg: w.dmg,
            kind,
            pierce: w.pierce,
        },
    );
}

fn push_bullet(s: &mut State, b: Bullet) {
    if (s.bullet_count as usize) < MAX_BULLETS {
        s.bullets[s.bullet_count as usize] = b;
        s.bullet_count += 1;
    }
}

/// Lobs a grenade at the aim point (or a fixed distance along the aim).
fn throw_grenade(s: &mut State, i: usize, ax: f32, ay: f32, alen: f32) {
    let p = s.players[i];
    let (dx, dy, dist) = if alen > 1.0 {
        (ax / alen, ay / alen, alen.clamp(120.0, 560.0))
    } else {
        (p.aim_x, p.aim_y, 350.0)
    };
    let v = dist / (GRENADE_FLIGHT as f32 * DT);
    push_bullet(
        s,
        Bullet {
            x: p.x,
            y: p.y,
            vx: dx * v,
            vy: dy * v,
            owner: i as u32,
            ttl: GRENADE_FLIGHT,
            dmg: GRENADE_DMG,
            kind: shot::GRENADE,
            pierce: 0,
        },
    );
}

/// Throws back and stuns every zombie nearby, and wipes out their shots.
fn shockwave(s: &mut State, i: usize) {
    let p = s.players[i];
    for z in &mut s.zombies[..s.zombie_count as usize] {
        let (dx, dy) = (z.x - p.x, z.y - p.y);
        let d2 = dx * dx + dy * dy;
        if d2 > sq(NOVA_R) {
            continue;
        }
        let d = sqrt(d2);
        let (nx, ny) = if d > 0.01 {
            (dx / d, dy / d)
        } else {
            (1.0, 0.0)
        };
        let mut push = (NOVA_R - d) * 0.7 + 30.0;
        if z.kind == enemy::BRUTE {
            push *= 0.4;
        }
        let (x, y) =
            push_out_of_walls(z.x + nx * push, z.y + ny * push, ENEMIES[z.kind as usize].r);
        z.x = x;
        z.y = y;
        z.stun = NOVA_STUN;
        z.hp -= NOVA_DMG;
        z.flash = 6;
        z.last_hit = i as u32;
    }
    let mut b = 0;
    while b < s.bullet_count as usize {
        let x = s.bullets[b];
        if x.owner == ENEMY && dist2(x.x, x.y, p.x, p.y) < sq(NOVA_R) {
            s.bullet_count -= 1;
            s.bullets[b] = s.bullets[s.bullet_count as usize];
        } else {
            b += 1;
        }
    }
    if s.mode == MODE_TDM {
        for t in 0..s.num_players as usize {
            let q = &mut s.players[t];
            if q.alive == 1 && q.team != p.team && dist2(q.x, q.y, p.x, p.y) < sq(NOVA_R) {
                q.slow_t = q.slow_t.max(90);
            }
        }
    }
    add_fx(s, p.x, p.y, NOVA_R, 20, FX_NOVA);
}

/// Hurts player `t` unless something protects them. `by` is credited with
/// the kill in Team deathmatch; `grace` protects them briefly afterwards.
fn hurt(s: &mut State, t: usize, dmg: i32, by: u32, grace: u32) {
    let p = &mut s.players[t];
    if p.alive == 0 || p.shield > 0 || p.bubble_t > 0 || p.dash_t > 0 {
        return;
    }
    p.hp -= dmg;
    p.hurt_t = 0;
    if grace > 0 {
        p.shield = grace;
    }
    if p.hp > 0 {
        return;
    }
    p.hp = 0;
    p.alive = 0;
    p.respawn = RESPAWN_TICKS;
    p.deaths += 1;
    p.combo = 0;
    p.combo_t = 0;
    p.rapid_t = 0;
    p.spread_t = 0;
    p.speed_t = 0;
    p.bubble_t = 0;
    p.slow_t = 0;
    p.weapon = weapon::PISTOL;
    p.ammo = 0;
    let team = p.team;
    if s.mode == MODE_HORDE {
        let p = &mut s.players[t];
        p.lives = p.lives.saturating_sub(1);
        if p.lives == 0 {
            p.respawn = 0;
        }
    }
    let k = by as usize;
    if s.mode == MODE_TDM && k < s.num_players as usize && s.players[k].team != team {
        s.players[k].kills += 1;
        let kt = s.players[k].team as usize & 1;
        s.team_score[kt] += 1;
        award_kill(s, k, KILL_POINTS);
    }
}

// ---------------------------------------------------------------- shots

fn step_bullets(s: &mut State) {
    let np = s.num_players as usize;
    let mut i = 0;
    while i < s.bullet_count as usize {
        let mut b = s.bullets[i];
        b.x += b.vx * DT;
        b.y += b.vy * DT;
        b.ttl = b.ttl.saturating_sub(1);
        let blasts = b.kind == shot::ROCKET || b.kind == shot::GRENADE;
        let mut dead = b.ttl == 0 || hits_wall(b.x, b.y, BULLET_R);
        let mut boom = dead && blasts;

        if !dead && b.owner == ENEMY {
            for t in 0..np {
                let p = &s.players[t];
                if p.alive == 1 && dist2(p.x, p.y, b.x, b.y) < sq(PLAYER_R + 8.0) {
                    dead = true;
                    if b.kind == shot::WEB && p.bubble_t == 0 && p.dash_t == 0 {
                        s.players[t].slow_t = WEB_SLOW;
                    }
                    hurt(s, t, b.dmg, NOBODY, 0);
                    break;
                }
            }
        } else if !dead && s.mode == MODE_TDM && b.kind != shot::GRENADE {
            let shooter_team = s.players[b.owner as usize].team;
            for t in 0..np {
                let p = &s.players[t];
                if p.alive == 0 || t as u32 == b.owner || p.team == shooter_team {
                    continue;
                }
                if dist2(p.x, p.y, b.x, b.y) < sq(PLAYER_R + BULLET_R) {
                    dead = true;
                    if b.kind == shot::ROCKET {
                        boom = true;
                    } else {
                        hurt(s, t, b.dmg, b.owner, 0);
                    }
                    break;
                }
            }
        }
        if boom {
            let (r, dmg) = if b.kind == shot::ROCKET {
                (ROCKET_R, ROCKET_DMG)
            } else {
                (GRENADE_R, GRENADE_DMG)
            };
            player_blast(s, b.x, b.y, r, dmg, b.owner);
        }
        if dead {
            s.bullet_count -= 1;
            s.bullets[i] = s.bullets[s.bullet_count as usize];
        } else {
            s.bullets[i] = b;
            i += 1;
        }
    }
}

/// A player's rocket or grenade: hurts zombies, and in Team deathmatch the
/// other team; never the thrower's own side.
fn player_blast(s: &mut State, x: f32, y: f32, r: f32, dmg: i32, owner: u32) {
    let team = s.players[owner as usize % MAX_PLAYERS].team;
    let pdmg = if s.mode == MODE_TDM {
        BLAST_PLAYER_DMG
    } else {
        0
    };
    explode(s, x, y, r, dmg, pdmg, owner, team);
}

/// Damages every zombie within `r` (credited to `credit`) and every player
/// not on `spare_team` (pass [`NOBODY`] to hurt everyone).
#[allow(clippy::too_many_arguments)]
fn explode(
    s: &mut State,
    x: f32,
    y: f32,
    r: f32,
    zdmg: i32,
    pdmg: i32,
    credit: u32,
    spare_team: u32,
) {
    for z in &mut s.zombies[..s.zombie_count as usize] {
        let (dx, dy) = (z.x - x, z.y - y);
        let d2 = dx * dx + dy * dy;
        if d2 > sq(r) {
            continue;
        }
        z.hp -= zdmg;
        z.flash = 6;
        if credit != NOBODY {
            z.last_hit = credit;
        }
        let d = sqrt(d2);
        if d > 0.01 {
            let mut k = (1.0 - d / r) * 60.0;
            if z.kind == enemy::BRUTE {
                k *= 0.3;
            }
            let (nx, ny) = push_out_of_walls(
                z.x + dx / d * k,
                z.y + dy / d * k,
                ENEMIES[z.kind as usize].r,
            );
            z.x = nx;
            z.y = ny;
        }
    }
    if pdmg > 0 {
        for t in 0..s.num_players as usize {
            let p = &s.players[t];
            if p.alive == 0 || (spare_team != NOBODY && p.team == spare_team) {
                continue;
            }
            if dist2(p.x, p.y, x, y) < sq(r + PLAYER_R) {
                hurt(s, t, pdmg, credit, 0);
            }
        }
    }
    add_fx(s, x, y, r, 18, FX_BLAST);
}

// ---------------------------------------------------------------- zombies

fn step_waves(s: &mut State) {
    if s.mode == MODE_SWARM {
        s.wave = 1;
        s.wave_left = u32::MAX / 2;
        // Plain zombies, as fast as they fit: the stress test.
        let mut budget = 64;
        while s.zombie_count < s.param && budget > 0 {
            spawn_zombie(s, enemy::WALKER);
            budget -= 1;
        }
        return;
    }
    if s.wave_left == 0 && s.zombie_count == 0 {
        if s.wave_pause > 0 {
            s.wave_pause -= 1;
            return;
        }
        if s.wave > 0 {
            // Wave cleared: a bonus for everyone still in.
            let bonus = WAVE_BONUS * s.wave;
            for t in 0..s.num_players as usize {
                if !is_out(s, &s.players[t]) {
                    s.players[t].score = s.players[t].score.saturating_add(bonus);
                }
            }
            s.banner_t = 150;
            s.banner_bonus = bonus;
        }
        s.wave += 1;
        let w = s.wave;
        // More zombies with more players, but not twice as many for two.
        let players = s.num_players.max(1);
        let n = (8 + 6 * w + w * w) * (10 + 6 * (players - 1)) / 10;
        s.wave_left = n.min(s.param * 3);
        s.wave_pause = 150;
        s.spawn_t = 0;
    }
    // Trickle them in, faster in later waves, up to the alive cap.
    let cap = s.param.min(30 + 20 * s.wave);
    s.spawn_t += 1;
    let gap = 16u32.saturating_sub(s.wave).max(3);
    if s.spawn_t >= gap && s.wave_left > 0 && s.zombie_count < cap {
        s.spawn_t = 0;
        let kind = pick_kind(s);
        spawn_zombie(s, kind);
        s.wave_left -= 1;
    }
}

fn pick_kind(s: &mut State) -> u32 {
    let total: u32 = ENEMIES
        .iter()
        .filter(|e| e.from_wave <= s.wave)
        .map(|e| e.weight)
        .sum();
    let mut r = s.rng.next_u32() % total.max(1);
    for (k, e) in ENEMIES.iter().enumerate() {
        if e.from_wave > s.wave {
            continue;
        }
        if r < e.weight {
            return k as u32;
        }
        r -= e.weight;
    }
    enemy::WALKER
}

fn spawn_zombie(s: &mut State, kind: u32) {
    if s.zombie_count as usize >= MAX_ZOMBIES {
        return;
    }
    let np = s.num_players as usize;
    let mut at = (0.0, 0.0);
    // An edge point, away from every player if one can be found quickly.
    for _ in 0..6 {
        let edge = s.rng.next_u32() % 4;
        let t = s.rng.range(-1.0, 1.0);
        at = match edge {
            0 => (t * (HALF_W - 40.0), HALF_H - 30.0),
            1 => (t * (HALF_W - 40.0), -HALF_H + 30.0),
            2 => (HALF_W - 30.0, t * (HALF_H - 40.0)),
            _ => (-HALF_W + 30.0, t * (HALF_H - 40.0)),
        };
        let clear = s.players[..np]
            .iter()
            .all(|p| p.alive == 0 || dist2(p.x, p.y, at.0, at.1) > sq(SPAWN_CLEARANCE));
        if clear {
            break;
        }
    }
    let e = &ENEMIES[kind as usize];
    let speed = (s.rng.range(e.speed_lo, e.speed_hi) + s.wave as f32 * 2.0).min(e.speed_hi + 40.0);
    let cd = match kind {
        enemy::SPITTER => 60 + s.rng.next_u32() % SPIT_EVERY,
        enemy::WEBBER => 60 + s.rng.next_u32() % WEB_EVERY,
        _ => 0,
    };
    s.zombies[s.zombie_count as usize] = Zombie {
        x: at.0,
        y: at.1,
        speed,
        hp: e.hp,
        flash: 0,
        kind,
        cd,
        stun: 0,
        last_hit: NOBODY,
        fuse: 0,
        goal_x: 0.0,
        goal_y: 0.0,
        detour: 0,
    };
    s.zombie_count += 1;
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
        let z = s.zombies[i];
        let e = &ENEMIES[z.kind as usize];

        // The nearest living player.
        let mut best = f32::MAX;
        let mut target = None;
        for (t, p) in s.players[..np].iter().enumerate() {
            if p.alive == 0 {
                continue;
            }
            let d = dist2(p.x, p.y, z.x, z.y);
            if d < best {
                best = d;
                target = Some(t);
            }
        }
        let (tx, ty) = target
            .map(|t| (s.players[t].x, s.players[t].y))
            .unwrap_or((z.x, z.y));
        let d = sqrt(best.min(1e12));
        let (mut ux, mut uy) = (tx - z.x, ty - z.y);
        if d > 0.5 && target.is_some() {
            ux /= d;
            uy /= d;
        } else {
            ux = 0.0;
            uy = 0.0;
        }
        // The way to walk: straight at the target, or round a wall in the
        // way. Re-planned every few ticks, staggered across zombies.
        let (mut wx, mut wy) = (ux, uy);
        let mut detour = z.detour;
        let (mut gx, mut gy) = (z.goal_x, z.goal_y);
        if target.is_some() {
            if (s.tick as usize + i) % 8 == 0 {
                match detour_corner(z.x, z.y, tx, ty, e.r) {
                    Some((x, y)) => {
                        (gx, gy) = (x, y);
                        detour = 1;
                    }
                    None => detour = 0,
                }
            }
            if detour == 1 {
                let (vx, vy) = (gx - z.x, gy - z.y);
                let l = sqrt(vx * vx + vy * vy);
                if l > 4.0 {
                    (wx, wy) = (vx / l, vy / l);
                } else {
                    detour = 0;
                }
            }
        }

        let stunned = z.stun > 0;
        let fusing = z.kind == enemy::BOOMER && z.fuse > 0 && z.fuse != BLOWN;
        let ranged = z.kind == enemy::SPITTER || z.kind == enemy::WEBBER;
        let (mut dx, mut dy) = (0.0, 0.0);
        if !stunned && !fusing && target.is_some() {
            if ranged && d < RANGED_NEAR {
                (dx, dy) = (-ux, -uy);
            } else if ranged && d < RANGED_FAR {
                // Circle around the target at shooting distance.
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                (dx, dy) = (-uy * side * 0.6, ux * side * 0.6);
            } else {
                (dx, dy) = (wx, wy);
            }
        }
        let mut cd = z.cd;
        if ranged && !stunned && target.is_some() {
            cd = cd.saturating_sub(1);
            if cd == 0 && d < RANGED_REACH {
                let web = z.kind == enemy::WEBBER;
                let (speed, dmg, kind) = if web {
                    (WEB_SPEED, WEB_DMG, shot::WEB)
                } else {
                    (SPIT_SPEED, SPIT_DMG, shot::SPIT)
                };
                push_bullet(
                    s,
                    Bullet {
                        x: z.x + ux * (e.r + 6.0),
                        y: z.y + uy * (e.r + 6.0),
                        vx: ux * speed,
                        vy: uy * speed,
                        owner: ENEMY,
                        ttl: ENEMY_SHOT_TTL,
                        dmg,
                        kind,
                        pierce: 0,
                    },
                );
                cd = if web { WEB_EVERY } else { SPIT_EVERY };
            } else if cd == 0 {
                cd = 1;
            }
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
                    let o = &s.zombies[j];
                    let (ox, oy) = (z.x - o.x, z.y - o.y);
                    let d2 = ox * ox + oy * oy;
                    let r = e.r + ENEMIES[o.kind as usize].r;
                    if d2 < r * r && d2 > 0.0001 {
                        let dd = sqrt(d2);
                        let push = (r - dd) / dd;
                        sx += ox * push;
                        sy += oy * push;
                    }
                }
            }
        }
        if z.kind == enemy::BRUTE {
            sx *= 0.3;
            sy *= 0.3;
        }

        let zm = &mut s.zombies[i];
        zm.cd = cd;
        zm.detour = detour;
        zm.goal_x = gx;
        zm.goal_y = gy;
        zm.flash = zm.flash.saturating_sub(1);
        zm.stun = zm.stun.saturating_sub(1);
        let nx = z.x + dx * z.speed * DT + sx * 0.8;
        let ny = z.y + dy * z.speed * DT + sy * 0.8;
        let (nx, ny) = push_out_of_walls(nx, ny, e.r);
        zm.x = nx;
        zm.y = ny;

        if z.kind == enemy::BOOMER {
            if fusing {
                zm.fuse -= 1;
                if zm.fuse == 0 {
                    // Goes off; `reap` makes the blast.
                    zm.hp = 0;
                }
            } else if z.fuse == 0 && !stunned && target.is_some() && d < BOOMER_TRIGGER {
                zm.fuse = BOOMER_FUSE;
            }
            continue;
        }

        // Bite.
        if e.bite > 0 && !stunned {
            for t in 0..np {
                let p = &s.players[t];
                if p.alive == 1 && dist2(p.x, p.y, nx, ny) < sq(PLAYER_R + e.r) {
                    hurt(s, t, e.bite, NOBODY, BITE_GRACE);
                }
            }
        }
    }
}

fn bullets_vs_zombies(s: &mut State) {
    let g = unsafe { &*(&raw const GRID) };
    let mut i = 0;
    while i < s.bullet_count as usize {
        let b = s.bullets[i];
        if b.owner == ENEMY || b.kind == shot::GRENADE {
            i += 1;
            continue;
        }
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
                    let z = &s.zombies[j];
                    let r = ENEMIES[z.kind as usize].r;
                    if z.hp > 0 && dist2(z.x, z.y, b.x, b.y) < sq(r + BULLET_R) {
                        hit = Some(j);
                        break 'search;
                    }
                }
            }
        }
        let Some(j) = hit else {
            i += 1;
            continue;
        };
        if b.kind == shot::ROCKET {
            s.bullet_count -= 1;
            s.bullets[i] = s.bullets[s.bullet_count as usize];
            player_blast(s, b.x, b.y, ROCKET_R, ROCKET_DMG, b.owner);
            continue;
        }
        let z = &mut s.zombies[j];
        z.hp -= b.dmg;
        z.flash = 6;
        z.last_hit = b.owner;
        // Knockback along the bullet direction; brutes barely move.
        let k = if z.kind == enemy::BRUTE { 0.002 } else { 0.008 };
        z.x += b.vx * k;
        z.y += b.vy * k;
        if b.pierce > 0 {
            s.bullets[i].pierce -= 1;
            i += 1;
        } else {
            s.bullet_count -= 1;
            s.bullets[i] = s.bullets[s.bullet_count as usize];
        }
    }
}

/// Sets off dead boomers (which may set off more), then removes the dead,
/// crediting kills and dropping power-ups.
fn reap(s: &mut State) {
    for _ in 0..16 {
        let mut any = false;
        for j in 0..s.zombie_count as usize {
            let z = s.zombies[j];
            if z.hp <= 0 && z.kind == enemy::BOOMER && z.fuse != BLOWN {
                s.zombies[j].fuse = BLOWN;
                explode(
                    s,
                    z.x,
                    z.y,
                    BOOMER_R,
                    BOOMER_ZOMBIE_DMG,
                    BOOMER_PLAYER_DMG,
                    z.last_hit,
                    NOBODY,
                );
                any = true;
            }
        }
        if !any {
            break;
        }
    }
    let mut j = 0;
    while j < s.zombie_count as usize {
        let z = s.zombies[j];
        if z.hp > 0 {
            j += 1;
            continue;
        }
        let k = z.last_hit as usize;
        if k < s.num_players as usize {
            s.players[k].kills += 1;
            s.zombie_kills += 1;
            award_kill(s, k, ENEMIES[z.kind as usize].points);
            if s.mode == MODE_HORDE && s.rng.next_f32() < PICKUP_DROP_CHANCE {
                let (x, y) = push_out_of_walls(z.x, z.y, PICKUP_R);
                spawn_pickup(s, x, y);
            }
        }
        s.zombie_count -= 1;
        s.zombies[j] = s.zombies[s.zombie_count as usize];
    }
}

// ---------------------------------------------------------------- power-ups

fn random_power(s: &mut State) -> u32 {
    match s.rng.next_u32() % 100 {
        0..=21 => power::MEDKIT,
        22..=31 => power::RAPID,
        32..=39 => power::SPREAD,
        40..=47 => power::SPEED,
        48..=55 => power::SHIELD,
        56..=67 => power::GUN + weapon::SMG,
        68..=79 => power::GUN + weapon::SHOTGUN,
        80..=87 => power::GUN + weapon::RAIL,
        88..=94 => power::GUN + weapon::LAUNCHER,
        _ if limited_lives(s) => power::LIFE,
        _ => power::MEDKIT,
    }
}

fn spawn_pickup(s: &mut State, x: f32, y: f32) {
    if s.pickup_count as usize >= MAX_PICKUPS {
        return;
    }
    let kind = random_power(s);
    s.pickups[s.pickup_count as usize] = Pickup {
        x,
        y,
        kind,
        ttl: PICKUP_TTL,
    };
    s.pickup_count += 1;
}

/// A random open spot, away from walls.
fn open_spot(s: &mut State) -> (f32, f32) {
    for _ in 0..12 {
        let x = s.rng.range(-HALF_W + 100.0, HALF_W - 100.0);
        let y = s.rng.range(-HALF_H + 100.0, HALF_H - 100.0);
        if !hits_wall(x, y, PICKUP_R + 30.0) {
            return (x, y);
        }
    }
    (0.0, -300.0)
}

fn step_pickups(s: &mut State) {
    s.pickup_timer += 1;
    if s.pickup_timer >= PICKUP_EVERY {
        s.pickup_timer = 0;
        if (s.pickup_count as usize) < MAX_PICKUPS {
            let (x, y) = open_spot(s);
            spawn_pickup(s, x, y);
        }
    }
    let n = s.num_players as usize;
    let mut i = 0;
    while i < s.pickup_count as usize {
        let pk = s.pickups[i];
        let taker = (0..n).find(|&t| {
            let p = &s.players[t];
            p.alive == 1 && dist2(p.x, p.y, pk.x, pk.y) < sq(PLAYER_R + PICKUP_R)
        });
        if let Some(t) = taker {
            apply_power(s, t, pk.kind);
        }
        let ttl = pk.ttl.saturating_sub(1);
        if taker.is_some() || ttl == 0 {
            s.pickup_count -= 1;
            s.pickups[i] = s.pickups[s.pickup_count as usize];
        } else {
            s.pickups[i].ttl = ttl;
            i += 1;
        }
    }
}

fn apply_power(s: &mut State, t: usize, kind: u32) {
    let p = &mut s.players[t];
    match kind {
        power::MEDKIT => p.hp = (p.hp + MEDKIT_HP).min(PLAYER_HP),
        power::RAPID => p.rapid_t = POWER_TICKS,
        power::SPREAD => p.spread_t = POWER_TICKS,
        power::SPEED => p.speed_t = POWER_TICKS,
        power::SHIELD => p.bubble_t = SHIELD_TICKS,
        power::LIFE => p.lives = (p.lives + 1).min(MAX_LIVES),
        _ => {
            let w = (kind - power::GUN) % WEAPONS.len() as u32;
            // The same gun again tops up its ammo.
            p.ammo = if p.weapon == w {
                p.ammo + WEAPONS[w as usize].ammo
            } else {
                WEAPONS[w as usize].ammo
            };
            p.weapon = w;
        }
    }
    p.toast_kind = kind;
    p.toast_t = TOAST_TICKS;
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

/// Where along a→b (0 to 1) the segment enters the box (centre, half
/// sizes), if it does.
fn segment_enters_box(
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    half: (f32, f32),
) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, d, lo, hi) in [
        (a.0, b.0 - a.0, c.0 - half.0, c.0 + half.0),
        (a.1, b.1 - a.1, c.1 - half.1, c.1 + half.1),
    ] {
        if d.abs() < 1e-6 {
            if p < lo || p > hi {
                return None;
            }
        } else {
            let (mut ta, mut tb) = ((lo - p) / d, (hi - p) / d);
            if ta > tb {
                core::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(t0)
}

/// The first inner wall (expanded by `r`) on the way a→b, if any.
/// The four outer walls are the arena's edges: nothing walks round them.
fn first_block(a: (f32, f32), b: (f32, f32), r: f32) -> Option<(f32, f32, f32, f32)> {
    let mut first: Option<(f32, (f32, f32, f32, f32))> = None;
    for &(cx, cy, hw, hh) in &WALLS[4..] {
        if let Some(t) = segment_enters_box(a, b, (cx, cy), (hw + r, hh + r)) {
            if first.is_none_or(|(ft, _)| t < ft) {
                first = Some((t, (cx, cy, hw, hh)));
            }
        }
    }
    first.map(|(_, w)| w)
}

/// If an inner wall blocks the straight way from (x, y) to (tx, ty), the
/// corner of the first one to head for: of those in plain view, the one
/// making the shortest way round.
fn detour_corner(x: f32, y: f32, tx: f32, ty: f32, r: f32) -> Option<(f32, f32)> {
    let (cx, cy, hw, hh) = first_block((x, y), (tx, ty), r)?;
    let (ex, ey) = (hw + r + 24.0, hh + r + 24.0);
    let mut best: Option<(f32, (f32, f32))> = None;
    let mut fallback: Option<(f32, (f32, f32))> = None;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let (kx, ky) = (cx + sx * ex, cy + sy * ey);
        // Not the corner it is standing at: from there, the next one round.
        if dist2(x, y, kx, ky) < sq(30.0) {
            continue;
        }
        let len = sqrt(dist2(x, y, kx, ky)) + sqrt(dist2(kx, ky, tx, ty));
        if fallback.is_none_or(|(b, _)| len < b) {
            fallback = Some((len, (kx, ky)));
        }
        if first_block((x, y), (kx, ky), r).is_none() && best.is_none_or(|(b, _)| len < b) {
            best = Some((len, (kx, ky)));
        }
    }
    best.or(fallback).map(|(_, k)| k)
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

    fn circle(&mut self, x: f32, y: f32, r: f32, color: u32, role: u8, layer: u8) {
        self.push(
            shape::CIRCLE,
            x,
            y,
            r * 2.0,
            r * 2.0,
            0.0,
            color,
            role,
            layer,
        );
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

/// Like [`num`], with thousands separators.
fn big(buf: &mut [u8; 14], mut v: u32) -> &[u8] {
    let mut i = buf.len();
    let mut digits = 0;
    loop {
        if digits > 0 && digits % 3 == 0 {
            i -= 1;
            buf[i] = b',';
        }
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        digits += 1;
        if v == 0 {
            break;
        }
    }
    &buf[i..]
}

const WHITE: u32 = 0xf1f5f9ff;
const DIM: u32 = 0x94a3b8ff;
const GOLD: u32 = 0xfbbf24ff;

fn with_alpha(color: u32, a: u32) -> u32 {
    (color & 0xffffff00) | (a & 0xff)
}

#[unsafe(no_mangle)]
pub extern "C" fn mehfil_render(local: u32) -> u32 {
    let s = state();
    let local = local as usize;
    let me = if local < s.num_players as usize {
        Some(&s.players[local])
    } else {
        None
    };
    // Out of lives: watch whoever is still playing.
    let watched = match me {
        Some(p) if is_out(s, p) => s.players[..s.num_players as usize]
            .iter()
            .find(|q| q.alive == 1)
            .or(me),
        _ => me,
    };
    let (cam_x, cam_y) = watched.map(|p| (p.x, p.y)).unwrap_or((0.0, 0.0));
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

    for pk in &s.pickups[..s.pickup_count as usize] {
        // Blink for the last three seconds.
        if !out.visible(pk.x, pk.y, 40.0) || (pk.ttl < 180 && (s.tick / 6) % 2 == 0) {
            continue;
        }
        let k = pk.kind as usize % power::COUNT;
        let color = POWER_COLORS[k];
        out.circle(pk.x, pk.y, 26.0, with_alpha(color, 0x30), role::NONE, 2);
        out.push(
            shape::RECT,
            pk.x,
            pk.y,
            30.0,
            30.0,
            0.785_398_2 + s.tick as f32 * 0.04,
            color,
            role::NONE,
            4,
        );
        out.text(
            anchor::WORLD,
            pk.x,
            pk.y - 9.0,
            if POWER_ICONS[k].len() > 2 { 12.0 } else { 15.0 },
            0x0f1117ff,
            &[POWER_ICONS[k]],
        );
    }

    for z in &s.zombies[..s.zombie_count as usize] {
        let e = &ENEMIES[z.kind as usize];
        if !out.visible(z.x, z.y, e.r * 1.5) {
            continue;
        }
        let mut r = e.r;
        let color = if z.flash > 0 {
            0xffffffff
        } else if z.kind == enemy::BOOMER && z.fuse > 0 && z.fuse != BLOWN {
            // Swelling and flashing before it goes off.
            r *= 1.0 + 0.35 * (1.0 - z.fuse as f32 / BOOMER_FUSE as f32);
            if (z.fuse / 4) % 2 == 0 {
                0xfdba74ff
            } else {
                0xffffffff
            }
        } else if z.stun > 0 {
            0x3b5b8aff
        } else {
            e.color
        };
        out.circle(z.x, z.y, r, color, role::ENEMY, 3);
        if z.kind == enemy::BRUTE {
            // A darker core so brutes read as heavy.
            out.circle(z.x, z.y, r * 0.45, 0x2e2136ff, role::NONE, 4);
        }
    }

    for b in &s.bullets[..s.bullet_count as usize] {
        if !out.visible(b.x, b.y, 12.0) {
            continue;
        }
        match b.kind {
            shot::SPIT => out.circle(b.x, b.y, 7.0, 0x84cc16ff, role::NONE, 5),
            shot::WEB => out.circle(b.x, b.y, 10.0, 0xe2e8f0cc, role::NONE, 5),
            shot::GRENADE => {
                out.circle(b.x, b.y, 9.0, 0x365314ff, role::NONE, 5);
                out.circle(b.x, b.y, 4.0, 0xbef264ff, role::NONE, 6);
            }
            shot::ROCKET => out.push(
                shape::RECT,
                b.x,
                b.y,
                18.0,
                8.0,
                libm::atan2f(b.vy, b.vx),
                0xf87171ff,
                role::NONE,
                5,
            ),
            _ => {
                let friendly =
                    b.owner != ENEMY && s.players[b.owner as usize % MAX_PLAYERS].team == my_team;
                let color = if friendly { 0xfde68aff } else { 0xfca5a5ff };
                out.circle(b.x, b.y, BULLET_R, color, role::NONE, 5);
            }
        }
    }

    for fx in &s.fx {
        if fx.t == 0 || !out.visible(fx.x, fx.y, fx.r) {
            continue;
        }
        let k = fx.t as f32 / fx.life.max(1) as f32;
        let r = fx.r * (1.0 - 0.6 * k * k);
        out.circle(
            fx.x,
            fx.y,
            r,
            // Faint, and fading fast: never hides what is underneath.
            with_alpha(fx.color, (k * k * 80.0) as u32),
            role::NONE,
            9,
        );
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
        if p.bubble_t > 0 && (p.bubble_t > 90 || (s.tick / 5) % 2 == 0) {
            out.circle(p.x, p.y, PLAYER_R + 14.0, 0xa78bfa55, role::NONE, 5);
        }
        if p.slow_t > 0 {
            out.circle(p.x, p.y, PLAYER_R + 8.0, 0xe2e8f055, role::NONE, 5);
        }
        if i == local && p.toast_t > 0 {
            let k = p.toast_kind as usize % power::COUNT;
            let rise = (TOAST_TICKS - p.toast_t) as f32 * 0.6;
            out.text(
                anchor::WORLD,
                p.x,
                p.y + PLAYER_R + 50.0 + rise,
                20.0,
                POWER_COLORS[k],
                &[b"+ ", POWER_NAMES[k]],
            );
        }
        let blink = p.shield > 0 && (s.tick / 4) % 2 == 0;
        let fill = if p.dash_t > 0 {
            0x60a5faff
        } else if blink {
            0x475569ff
        } else {
            0x262c3aff
        };
        let rot = libm::atan2f(p.aim_y, p.aim_x);
        out.circle(p.x, p.y, PLAYER_R, fill, r, 6);
        let gun = &WEAPONS[p.weapon as usize % WEAPONS.len()];
        let (len, wid) = if p.weapon == weapon::PISTOL {
            (18.0, 8.0)
        } else {
            (26.0, 10.0)
        };
        out.push(
            shape::RECT,
            p.x + p.aim_x * (PLAYER_R + len / 2.0 - 7.0),
            p.y + p.aim_y * (PLAYER_R + len / 2.0 - 7.0),
            len,
            wid,
            rot,
            gun.color,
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

    hud(s, &mut out, me, my_team);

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

fn hud(s: &State, out: &mut Out, me: Option<&Player>, my_team: u32) {
    let (mut a, mut b, mut c, mut d) = ([0u8; 10], [0u8; 10], [0u8; 10], [0u8; 10]);
    let mut big_buf = [0u8; 14];
    let Some(p) = me else { return };

    // Top left: health and lives (one line: touch buttons sit below it).
    if p.alive == 1 {
        let hp = num(&mut a, p.hp as u32);
        if limited_lives(s) {
            out.text(
                anchor::TOP_LEFT,
                0.0,
                0.0,
                26.0,
                WHITE,
                &[b"HP ", hp, b"   Lives ", num(&mut b, p.lives)],
            );
        } else {
            out.text(anchor::TOP_LEFT, 0.0, 0.0, 26.0, WHITE, &[b"HP ", hp]);
        }
    }

    // Top centre: the score, and how the match stands.
    if s.mode == MODE_SWARM {
        out.text(
            anchor::TOP_CENTER,
            0.0,
            0.0,
            24.0,
            WHITE,
            &[b"Swarm   Zombies ", num(&mut c, s.zombie_count)],
        );
    } else {
        out.text(
            anchor::TOP_CENTER,
            0.0,
            0.0,
            30.0,
            WHITE,
            &[b"Score ", big(&mut big_buf, p.score)],
        );
        if s.mode == MODE_TDM {
            let mine = if my_team == 1 { 1 } else { 0 };
            out.text(
                anchor::TOP_CENTER,
                0.0,
                38.0,
                18.0,
                DIM,
                &[
                    b"Us ",
                    num(&mut c, s.team_score[mine]),
                    b"  -  ",
                    num(&mut d, s.team_score[1 - mine]),
                    b" Them   (first to 25)",
                ],
            );
        } else {
            out.text(
                anchor::TOP_CENTER,
                0.0,
                38.0,
                18.0,
                DIM,
                &[
                    b"Wave ",
                    num(&mut c, s.wave),
                    b"   Zombies ",
                    num(&mut d, s.zombie_count + s.wave_left),
                ],
            );
        }
    }

    // Top right: kills, and the combo while it runs.
    let (mut e, mut f) = ([0u8; 10], [0u8; 10]);
    out.text(
        anchor::TOP_RIGHT,
        0.0,
        0.0,
        22.0,
        DIM,
        &[
            b"Kills ",
            num(&mut e, p.kills),
            b"  Deaths ",
            num(&mut f, p.deaths),
        ],
    );
    if p.combo_t > 0 && p.combo >= 3 && s.mode != MODE_SWARM {
        let (mut g, mut h) = ([0u8; 10], [0u8; 10]);
        let mult = combo_mult(p.combo);
        let (sep, m): (&[u8], &[u8]) = if mult > 1 {
            (b"   x", num(&mut h, mult))
        } else {
            (b"", b"")
        };
        out.text(
            anchor::TOP_RIGHT,
            0.0,
            32.0,
            22.0,
            GOLD,
            &[b"Combo ", num(&mut g, p.combo), sep, m],
        );
    }

    // Bottom centre: the gun, and power-ups running, each in its colour.
    if p.alive == 1 {
        let w = &WEAPONS[p.weapon as usize % WEAPONS.len()];
        let mut ammo = [0u8; 10];
        let count: &[u8] = if w.ammo > 0 {
            num(&mut ammo, p.ammo)
        } else {
            b""
        };
        out.text(
            anchor::BOTTOM_CENTER,
            0.0,
            -84.0,
            24.0,
            w.color,
            &[w.name, b"  ", count],
        );
    }
    let timers = [
        (power::RAPID, p.rapid_t),
        (power::SPREAD, p.spread_t),
        (power::SPEED, p.speed_t),
        (power::SHIELD, p.bubble_t),
    ];
    let active = timers.iter().filter(|(_, t)| *t > 0).count() + (p.slow_t > 0) as usize;
    let mut k = 0;
    let slot = |out: &mut Out, k: &mut usize, color: u32, parts: &[&[u8]]| {
        let x = (*k as f32 - (active as f32 - 1.0) / 2.0) * 190.0;
        out.text(anchor::BOTTOM_CENTER, x, -48.0, 20.0, color, parts);
        *k += 1;
    };
    if p.alive == 1 {
        for &(kind, t) in &timers {
            if t == 0 {
                continue;
            }
            let mut secs = [0u8; 10];
            slot(
                out,
                &mut k,
                POWER_COLORS[kind as usize],
                &[
                    POWER_NAMES[kind as usize],
                    b" ",
                    num(&mut secs, t / mehfil_abi::TICK_HZ + 1),
                    b"s",
                ],
            );
        }
        if p.slow_t > 0 {
            slot(out, &mut k, 0xcbd5e1ff, &[b"Webbed - slowed"]);
        }
    }

    // Centre: what is happening to me, or to the match.
    if s.over != 0 {
        let line: &[u8] = match s.mode {
            MODE_TDM if s.winner == my_team => b"Your team wins!",
            MODE_TDM => b"Your team lost",
            _ => b"Game over",
        };
        out.text(anchor::CENTER, 0.0, -150.0, 48.0, WHITE, &[line]);
    } else if is_out(s, p) {
        out.text(
            anchor::CENTER,
            0.0,
            -150.0,
            30.0,
            WHITE,
            &[b"Out of lives - watching the others"],
        );
    } else if p.alive == 0 {
        let secs = p.respawn / mehfil_abi::TICK_HZ + 1;
        let (mut r, mut l) = ([0u8; 10], [0u8; 10]);
        if limited_lives(s) {
            out.text(
                anchor::CENTER,
                0.0,
                0.0,
                34.0,
                WHITE,
                &[
                    b"Respawning in ",
                    num(&mut r, secs),
                    b"   (",
                    num(&mut l, p.lives),
                    if p.lives == 1 {
                        b" life left)"
                    } else {
                        b" lives left)"
                    },
                ],
            );
        } else {
            out.text(
                anchor::CENTER,
                0.0,
                0.0,
                34.0,
                WHITE,
                &[b"Respawning in ", num(&mut r, secs)],
            );
        }
    }
    if s.banner_t > 0 && s.over == 0 {
        let (mut w, mut bb) = ([0u8; 10], [0u8; 14]);
        out.text(
            anchor::CENTER,
            0.0,
            -220.0,
            30.0,
            GOLD,
            &[
                b"Wave ",
                num(&mut w, s.wave.saturating_sub(1)),
                b" cleared   +",
                big(&mut bb, s.banner_bonus),
            ],
        );
    }
}

/// How the match stands for `local`, for the platform's high scores. Reads
/// the state only, so it never affects the simulation.
#[unsafe(no_mangle)]
pub extern "C" fn mehfil_result(local: u32) -> u32 {
    let s = state();
    let r = unsafe { &mut *(&raw mut RESULT) };
    *r = MatchResult::default();
    if local < s.num_players {
        let p = &s.players[local as usize];
        r.score = p.score;
        r.stat = if s.mode == MODE_TDM { p.kills } else { s.wave };
        if s.over != 0 && s.tick.wrapping_sub(s.over_tick) >= OVER_SETTLE {
            r.over = 1;
            r.outcome = match s.mode {
                MODE_TDM if s.winner == p.team => 1,
                MODE_TDM => 2,
                _ => 0,
            };
        }
    }
    r as *const MatchResult as u32
}

fn skill(button: u16, cooldown: u32, max: u32, active: u32, color: u32, name: &[u8]) -> Skill {
    let mut s = Skill {
        button,
        cooldown: cooldown.min(u16::MAX as u32) as u16,
        cooldown_max: max.min(u16::MAX as u32) as u16,
        active: active.min(u16::MAX as u32) as u16,
        color,
        name: [0; 20],
    };
    let n = name.len().min(20);
    s.name[..n].copy_from_slice(&name[..n]);
    s
}

/// The local player's skills and cooldowns, for the platform to draw.
#[unsafe(no_mangle)]
pub extern "C" fn mehfil_skills(local: u32) -> u32 {
    let s = state();
    let bar = unsafe { &mut *(&raw mut SKILLS) };
    *bar = unsafe { core::mem::zeroed() };
    if local < s.num_players {
        let p = &s.players[local as usize];
        let skills: [Skill; MAX_SKILLS] = [
            skill(
                buttons::SKILL_1,
                p.dash_cd,
                DASH_COOLDOWN,
                p.dash_t,
                0x60a5faff,
                b"Dash",
            ),
            skill(
                buttons::SKILL_2,
                p.grenade_cd,
                GRENADE_COOLDOWN,
                0,
                0x84cc16ff,
                b"Grenade",
            ),
            skill(
                buttons::SKILL_3,
                p.nova_cd,
                NOVA_COOLDOWN,
                0,
                0x22d3eeff,
                b"Shockwave",
            ),
            skill(
                buttons::SKILL_4,
                p.adren_cd,
                ADREN_COOLDOWN,
                p.adren_t,
                0xf43f5eff,
                b"Adrenaline",
            ),
        ];
        bar.skills = skills;
        bar.count = MAX_SKILLS as u32;
    }
    bar as *const SkillBar as u32
}

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
