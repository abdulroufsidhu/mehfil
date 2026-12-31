//! The contract between the Mehfil platform (host) and a game extension (guest).
//!
//! A game is a WebAssembly module. The host owns the window, input, audio,
//! networking and rollback; the guest owns the rules. All simulation state
//! must live in the single region the guest reports through `mehfil_state`,
//! because that region is what the host snapshots for rollback and hashes
//! for desync detection.
//!
//! ## Guest exports (all required)
//!
//! | export                      | signature            | purpose |
//! |-----------------------------|----------------------|---------|
//! | `mehfil_abi`                | `() -> u32`          | must return [`ABI_VERSION`] |
//! | `mehfil_config`             | `() -> u32`          | pointer to an [`InitConfig`] the host fills before `mehfil_init` |
//! | `mehfil_init`               | `()`                 | build the initial state from the config |
//! | `mehfil_inputs`             | `() -> u32`          | pointer to an [`InputFrame`] the host fills before each step |
//! | `mehfil_step`               | `()`                 | advance one tick ([`TICK_HZ`] per second) |
//! | `mehfil_state`              | `() -> u64`          | `ptr << 32 \| len` of the simulation state region |
//! | `mehfil_render`             | `(local: u32) -> u32`| pointer to a [`FrameHeader`] describing what to draw |
//!
//! ## Optional guest exports
//!
//! | export                      | signature            | purpose |
//! |-----------------------------|----------------------|---------|
//! | `mehfil_result`             | `(local: u32) -> u32`| pointer to a [`MatchResult`] for `local`; read every frame, never during rollback |
//! | `mehfil_skills`             | `(local: u32) -> u32`| pointer to a [`SkillBar`] for `local`: the platform draws the cooldowns and the touch buttons |
//!
//! A mode whose manifest entry sets `scores = true` has its results kept by
//! the platform as a high-score table, so games need no storage of their own.
//!
//! ## Host imports (granted per capability)
//!
//! * module `mehfil` (always): `log(ptr, len)`
//! * module `mehfil_mp` (only with the `multiplayer` capability):
//!   `player_name(handle, ptr, cap) -> len`
//!
//! A module that imports something it was not granted fails to load.

#![no_std]

use bytemuck::{Pod, Zeroable};

/// Bump this whenever the layout of anything below changes.
pub const ABI_VERSION: u32 = 1;
/// Fixed simulation rate.
pub const TICK_HZ: u32 = 60;
/// Most players one session can hold.
pub const MAX_PLAYERS: usize = 8;

/// Button bits in [`Input::buttons`].
///
/// The skill buttons are mapped by the platform: keyboard Space/Q/E/R,
/// gamepad A/X/Y/B, and on-screen buttons on touch screens (only those a
/// game lists in its [`SkillBar`]).
pub mod buttons {
    pub const FIRE: u16 = 1 << 0;
    /// The first skill button.
    pub const DASH: u16 = 1 << 1;
    pub const ALT: u16 = 1 << 2;
    pub const SKILL_1: u16 = DASH;
    pub const SKILL_2: u16 = ALT;
    pub const SKILL_3: u16 = 1 << 3;
    pub const SKILL_4: u16 = 1 << 4;
    /// Every skill button, in slot order.
    pub const SKILLS: [u16; 4] = [SKILL_1, SKILL_2, SKILL_3, SKILL_4];
}

/// Most skills a [`SkillBar`] lists.
pub const MAX_SKILLS: usize = 4;

/// One skill and its cooldown. 32 bytes.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct Skill {
    /// The [`buttons`] bit that uses it.
    pub button: u16,
    /// Ticks until it can be used again; 0 when ready.
    pub cooldown: u16,
    /// Full cooldown in ticks, to draw how far along it is.
    pub cooldown_max: u16,
    /// Non-zero while its effect lasts.
    pub active: u16,
    /// 0xRRGGBBAA.
    pub color: u32,
    /// UTF-8, zero-padded.
    pub name: [u8; 20],
}

impl Skill {
    pub fn name(&self) -> &str {
        let len = self.name.iter().position(|&b| b == 0).unwrap_or(20);
        core::str::from_utf8(&self.name[..len]).unwrap_or("")
    }
}

/// The skills shown for one player, from the optional `mehfil_skills`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct SkillBar {
    pub count: u32,
    pub _pad: u32,
    pub skills: [Skill; MAX_SKILLS],
}

/// One player's input for one tick. This is the only game data that crosses
/// the network, so it is kept to 8 bytes.
#[repr(C)]
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Input {
    /// Movement stick, -127..=127 per axis (+y is up).
    pub move_x: i8,
    pub move_y: i8,
    /// [`buttons`] bitset.
    pub buttons: u16,
    /// Aim offset from the player in world units (+y is up).
    pub aim_x: i16,
    pub aim_y: i16,
}

/// Inputs for every player for one tick.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, Pod, Zeroable)]
pub struct InputFrame {
    pub inputs: [Input; MAX_PLAYERS],
    /// Bit `n` set: player `n` is connected this tick.
    pub connected: u32,
    pub _pad: u32,
}

/// Session parameters, identical on every peer.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, Pod, Zeroable)]
pub struct InitConfig {
    pub seed: u64,
    pub num_players: u32,
    /// Game-defined mode id (see the extension manifest).
    pub mode: u32,
    /// Team of each player.
    pub teams: [u8; MAX_PLAYERS],
    /// Game-defined extra knob, e.g. bot or horde size.
    pub param: u32,
    pub _pad: u32,
}

/// Outline role, resolved by the host into the player's colors:
/// self = blue, teammate = green, enemy = red.
pub mod role {
    pub const NONE: u8 = 0;
    pub const SELF: u8 = 1;
    pub const TEAM: u8 = 2;
    pub const ENEMY: u8 = 3;
}

pub mod shape {
    pub const CIRCLE: u8 = 0;
    pub const RECT: u8 = 1;
}

/// Where a [`TextCmd`] is anchored.
///
/// For every anchor but `WORLD`, a text's `x`/`y` are an offset from that
/// screen point in points (+y down), scaled with the window like its size.
pub mod anchor {
    pub const WORLD: u8 = 0;
    pub const TOP_LEFT: u8 = 1;
    pub const TOP_CENTER: u8 = 2;
    pub const TOP_RIGHT: u8 = 3;
    pub const CENTER: u8 = 4;
    pub const BOTTOM_CENTER: u8 = 5;
}

/// How a match stands for one player, from the optional `mehfil_result`.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct MatchResult {
    /// 0 while playing; 1 once the match is over and these numbers are
    /// final. Set it only after the end has been stable for a moment
    /// (half a second is plenty), so a rolled-back ending is never reported.
    pub over: u32,
    /// The player's score: what the high-score table ranks.
    pub score: u32,
    /// A second, game-defined number shown beside the score (the manifest's
    /// `stat_name` labels it), such as the wave reached.
    pub stat: u32,
    /// 0 no winner in this mode, 1 won, 2 lost.
    pub outcome: u32,
}

/// Top of the render output. Sprites and texts are arrays in guest memory.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, Pod, Zeroable)]
pub struct FrameHeader {
    /// World point at the center of the screen.
    pub cam_x: f32,
    pub cam_y: f32,
    /// World units visible vertically.
    pub cam_height: f32,
    /// Background color, 0xRRGGBBAA.
    pub clear: u32,
    pub sprites_ptr: u32,
    pub sprite_count: u32,
    pub texts_ptr: u32,
    pub text_count: u32,
}

/// One 2D shape. 32 bytes.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, Pod, Zeroable)]
pub struct DrawCmd {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rot: f32,
    /// 0xRRGGBBAA.
    pub color: u32,
    pub shape: u8,
    pub role: u8,
    /// Higher draws on top.
    pub layer: u8,
    pub _pad: u8,
    pub _pad2: u32,
}

/// Maximum bytes of a [`TextCmd`].
pub const TEXT_CAP: usize = 60;

/// One line of text. 80 bytes.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct TextCmd {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub color: u32,
    pub anchor: u8,
    pub _pad: u8,
    pub len: u16,
    pub text: [u8; TEXT_CAP],
}

impl Default for TextCmd {
    fn default() -> Self {
        Zeroable::zeroed()
    }
}

impl TextCmd {
    pub fn as_str(&self) -> &str {
        let len = (self.len as usize).min(TEXT_CAP);
        core::str::from_utf8(&self.text[..len]).unwrap_or("")
    }
}

/// Small deterministic RNG (PCG32) for games to keep inside their state.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, Pod, Zeroable)]
pub struct Pcg32 {
    pub state: u64,
    pub inc: u64,
}

impl Pcg32 {
    pub fn new(seed: u64, stream: u64) -> Self {
        let mut rng = Self {
            state: 0,
            inc: (stream << 1) | 1,
        };
        rng.next_u32();
        rng.state = rng.state.wrapping_add(seed);
        rng.next_u32();
        rng
    }

    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(6364136223846793005).wrapping_add(self.inc);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    /// Uniform in `[0, 1)`.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform in `[lo, hi)`.
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

const _: () = {
    assert!(core::mem::size_of::<Input>() == 8);
    assert!(core::mem::size_of::<DrawCmd>() == 32);
    assert!(core::mem::size_of::<TextCmd>() == 80);
    assert!(core::mem::size_of::<FrameHeader>() == 32);
    assert!(core::mem::size_of::<MatchResult>() == 16);
    assert!(core::mem::size_of::<Skill>() == 32);
};
