//! Turns keyboard, mouse and gamepad state into the game's 8-byte [`Input`].

use bevy::prelude::*;
use mehfil_abi::{Input, buttons};

/// World units from the player that a fully pushed right stick aims at.
const STICK_AIM_DISTANCE: f32 = 300.0;

/// Touch layout, in logical pixels. A touch's start position is its stick's
/// centre, so the sticks appear wherever the thumbs land.
pub const STICK_RADIUS: f32 = 70.0;
pub const DASH_RADIUS: f32 = 52.0;
pub const DASH_MARGIN: f32 = 96.0;
/// Touches that start this close to the top are for the on-screen buttons.
pub const BUTTON_BAND: f32 = 110.0;
/// The right stick fires once pushed this far.
const FIRE_DEADZONE: f32 = 18.0;

/// The smaller skill buttons around the dash button.
pub const SKILL_RADIUS: f32 = 38.0;
/// Where skills 2, 3 and 4 sit, from the dash button's centre: left,
/// up-left and up, so a thumb resting on dash reaches them all.
const SKILL_OFFSETS: [Vec2; 3] = [
    Vec2::new(-122.0, 8.0),
    Vec2::new(-92.0, -92.0),
    Vec2::new(8.0, -122.0),
];

pub fn dash_button(window: &Window) -> Vec2 {
    Vec2::new(window.width() - DASH_MARGIN, window.height() - DASH_MARGIN)
}

/// One on-screen action button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchButton {
    pub bit: u16,
    pub centre: Vec2,
    pub radius: f32,
}

/// The on-screen buttons for the skills a game lists (`bits`); just dash
/// for games that list none.
pub fn touch_buttons(window: &Window, bits: &[u16]) -> Vec<TouchButton> {
    let dash = dash_button(window);
    if bits.is_empty() {
        return vec![TouchButton {
            bit: buttons::DASH,
            centre: dash,
            radius: DASH_RADIUS,
        }];
    }
    bits.iter()
        .filter_map(|&bit| {
            let slot = buttons::SKILLS.iter().position(|&b| b == bit)?;
            Some(if slot == 0 {
                TouchButton {
                    bit,
                    centre: dash,
                    radius: DASH_RADIUS,
                }
            } else {
                TouchButton {
                    bit,
                    centre: dash + SKILL_OFFSETS[slot - 1],
                    radius: SKILL_RADIUS,
                }
            })
        })
        .collect()
}

/// What each active touch is doing.
#[derive(Clone, Copy)]
pub enum TouchRole {
    Move {
        origin: Vec2,
        at: Vec2,
    },
    Aim {
        origin: Vec2,
        at: Vec2,
    },
    /// Holding an action button: its [`buttons`] bit.
    Button(u16),
}

pub fn touch_roles(touches: &Touches, window: &Window, pads: &[TouchButton]) -> Vec<TouchRole> {
    touches
        .iter()
        .filter(|t| t.start_position().y > BUTTON_BAND)
        .map(|t| {
            let (origin, at) = (t.start_position(), t.position());
            // The nearest button the touch started on, if any.
            let pressed = pads
                .iter()
                .filter(|b| origin.distance(b.centre) <= b.radius * 1.25)
                .min_by(|a, b| {
                    origin
                        .distance(a.centre)
                        .total_cmp(&origin.distance(b.centre))
                });
            if let Some(b) = pressed {
                TouchRole::Button(b.bit)
            } else if origin.x < window.width() / 2.0 {
                TouchRole::Move { origin, at }
            } else {
                TouchRole::Aim { origin, at }
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn gather(
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    touches: &Touches,
    window: Option<&Window>,
    gamepads: &Query<&Gamepad>,
    cam_height: f32,
    ui_wants_pointer: bool,
    skills: &[u16],
) -> Input {
    let (mut mv, arrows, mut fire, mut held) = keyboard(keys, mouse, ui_wants_pointer);
    // The camera is centred on the local player, so aim is the cursor's
    // offset from the window centre, converted to world units.
    let mut aim = Vec2::ZERO;
    if let Some(w) = window {
        if let Some(cursor) = w.cursor_position() {
            let centre = Vec2::new(w.width(), w.height()) / 2.0;
            let world_per_px = cam_height / w.height().max(1.0);
            aim = (cursor - centre) * world_per_px;
            aim.y = -aim.y;
        }
    }
    if arrows != Vec2::ZERO {
        aim = arrows.normalize() * STICK_AIM_DISTANCE;
        fire = true;
    }

    for pad in gamepads.iter() {
        let l = pad.left_stick();
        if l.length() > 0.15 {
            mv = l;
        }
        let r = pad.right_stick();
        if r.length() > 0.25 {
            aim = r.normalize() * STICK_AIM_DISTANCE;
        }
        fire |=
            pad.pressed(GamepadButton::RightTrigger2) || pad.pressed(GamepadButton::RightTrigger);
        for (bit, pressed) in [
            (
                buttons::SKILL_1,
                pad.pressed(GamepadButton::South)
                    || pad.pressed(GamepadButton::LeftTrigger2)
                    || pad.pressed(GamepadButton::LeftTrigger),
            ),
            (buttons::SKILL_2, pad.pressed(GamepadButton::West)),
            (buttons::SKILL_3, pad.pressed(GamepadButton::North)),
            (buttons::SKILL_4, pad.pressed(GamepadButton::East)),
        ] {
            if pressed {
                held |= bit;
            }
        }
    }

    // Touch: twin virtual sticks. While any finger is down, touch decides
    // everything (Android may also mirror touches as mouse events).
    if let Some(w) = window {
        let roles = touch_roles(touches, w, &touch_buttons(w, skills));
        if !roles.is_empty() {
            mv = Vec2::ZERO;
            fire = false;
            let mut aimed = false;
            for role in roles {
                match role {
                    TouchRole::Move { origin, at } => {
                        let d = at - origin;
                        mv = Vec2::new(d.x, -d.y) / STICK_RADIUS;
                    }
                    TouchRole::Aim { origin, at } => {
                        let d = at - origin;
                        if d.length() > 4.0 {
                            aim = Vec2::new(d.x, -d.y).normalize() * STICK_AIM_DISTANCE;
                            aimed = true;
                        }
                        fire = d.length() > FIRE_DEADZONE;
                    }
                    TouchRole::Button(bit) => held |= bit,
                }
            }
            if !aimed && mv.length() > 0.1 {
                // Face where you walk when only the left stick is used.
                aim = mv.normalize() * STICK_AIM_DISTANCE;
            }
        }
    }

    pack(mv, aim, fire, held)
}

/// Keyboard keys for the skill buttons, in slot order.
pub const SKILL_KEYS: [(KeyCode, &str); 4] = [
    (KeyCode::Space, "Space"),
    (KeyCode::KeyQ, "Q"),
    (KeyCode::KeyE, "E"),
    (KeyCode::KeyR, "R"),
];
/// Gamepad buttons for the skill buttons, in slot order.
pub const SKILL_PAD_LABELS: [&str; 4] = ["A", "X", "Y", "B"];

/// Keyboard and mouse buttons: (move, arrow-key aim, fire, held skill bits).
///
/// WASD moves. The arrow keys are a second stick: hold one to aim that way
/// and fire. That keeps the game playable on laptops whose touchpad switches
/// off while keys are held (a common default).
fn keyboard(
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    ui_wants_pointer: bool,
) -> (Vec2, Vec2, bool, u16) {
    let axis = |pos: KeyCode, neg: KeyCode| {
        keys.pressed(pos) as i32 as f32 - keys.pressed(neg) as i32 as f32
    };
    let mv = Vec2::new(
        axis(KeyCode::KeyD, KeyCode::KeyA),
        axis(KeyCode::KeyW, KeyCode::KeyS),
    );
    let arrows = Vec2::new(
        axis(KeyCode::ArrowRight, KeyCode::ArrowLeft),
        axis(KeyCode::ArrowUp, KeyCode::ArrowDown),
    );
    let fire = !ui_wants_pointer && mouse.pressed(MouseButton::Left);
    let mut held = 0;
    for ((key, _), bit) in SKILL_KEYS.iter().zip(buttons::SKILLS) {
        if keys.pressed(*key) {
            held |= bit;
        }
    }
    // Shift and the right mouse button dash too.
    if keys.pressed(KeyCode::ShiftLeft) || mouse.pressed(MouseButton::Right) {
        held |= buttons::DASH;
    }
    (mv, arrows, fire, held)
}

pub fn pack(mv: Vec2, aim: Vec2, fire: bool, held: u16) -> Input {
    let mv = mv.clamp_length_max(1.0);
    Input {
        move_x: (mv.x * 127.0).round() as i8,
        move_y: (mv.y * 127.0).round() as i8,
        buttons: if fire { buttons::FIRE } else { 0 } | held,
        aim_x: aim.x.clamp(-32000.0, 32000.0) as i16,
        aim_y: aim.y.clamp(-32000.0, 32000.0) as i16,
    }
}

/// A wandering, always-firing stand-in player for automated tests.
pub fn bot(t: f32, seed: f32) -> Input {
    let a = t * 0.7 + seed;
    let mv = Vec2::new(a.cos(), (a * 1.3).sin());
    let aim = Vec2::new((t * 2.1 + seed).cos(), (t * 2.1 + seed).sin()) * 300.0;
    // Every skill now and then, each on its own rhythm.
    let mut held = 0;
    for (k, bit) in buttons::SKILLS.into_iter().enumerate() {
        if (t * (0.5 - 0.08 * k as f32) + seed).fract() < 0.02 {
            held |= bit;
        }
    }
    pack(mv, aim, true, held)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(codes: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut k = ButtonInput::default();
        for c in codes {
            k.press(*c);
        }
        k
    }

    #[test]
    fn skill_keys_set_their_bits() {
        let mouse = ButtonInput::default();
        let (_, _, _, bits) = keyboard(&held(&[KeyCode::KeyQ, KeyCode::KeyR]), &mouse, false);
        assert_eq!(bits, buttons::SKILL_2 | buttons::SKILL_4);
        let (_, _, _, bits) = keyboard(&held(&[KeyCode::ShiftLeft]), &mouse, false);
        assert_eq!(bits, buttons::DASH);
    }

    #[test]
    fn touch_buttons_follow_the_game_skills() {
        let w = Window::default();
        // No skills listed: the plain dash button.
        let legacy = touch_buttons(&w, &[]);
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].bit, buttons::DASH);
        let all = touch_buttons(&w, &buttons::SKILLS);
        assert_eq!(all.len(), 4);
        // Buttons never overlap.
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(a.centre.distance(b.centre) > a.radius + b.radius);
            }
        }
    }

    #[test]
    fn wasd_moves_and_arrows_aim_independently() {
        let mouse = ButtonInput::default();
        let (mv, arrows, fire, _) = keyboard(
            &held(&[KeyCode::KeyW, KeyCode::KeyD, KeyCode::ArrowLeft]),
            &mouse,
            false,
        );
        assert_eq!(mv, Vec2::new(1.0, 1.0));
        assert_eq!(arrows, Vec2::new(-1.0, 0.0));
        assert!(!fire, "arrow fire is decided by the caller");

        // Arrows alone don't move the player any more.
        let (mv, arrows, _, _) = keyboard(&held(&[KeyCode::ArrowUp]), &mouse, false);
        assert_eq!(mv, Vec2::ZERO);
        assert_eq!(arrows, Vec2::new(0.0, 1.0));
    }
}
