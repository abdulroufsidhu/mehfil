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

pub fn dash_button(window: &Window) -> Vec2 {
    Vec2::new(window.width() - DASH_MARGIN, window.height() - DASH_MARGIN)
}

/// What each active touch is doing.
#[derive(Clone, Copy)]
pub enum TouchRole {
    Move { origin: Vec2, at: Vec2 },
    Aim { origin: Vec2, at: Vec2 },
    Dash,
}

pub fn touch_roles(touches: &Touches, window: &Window) -> Vec<TouchRole> {
    let dash = dash_button(window);
    touches
        .iter()
        .filter(|t| t.start_position().y > BUTTON_BAND)
        .map(|t| {
            let (origin, at) = (t.start_position(), t.position());
            if origin.distance(dash) <= DASH_RADIUS * 1.3 {
                TouchRole::Dash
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
) -> Input {
    let (mut mv, arrows, mut fire, mut dash) = keyboard(keys, mouse, ui_wants_pointer);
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
        dash |= pad.pressed(GamepadButton::LeftTrigger2)
            || pad.pressed(GamepadButton::LeftTrigger)
            || pad.pressed(GamepadButton::South);
    }

    // Touch: twin virtual sticks. While any finger is down, touch decides
    // everything (Android may also mirror touches as mouse events).
    if let Some(w) = window {
        let roles = touch_roles(touches, w);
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
                    TouchRole::Dash => dash = true,
                }
            }
            if !aimed && mv.length() > 0.1 {
                // Face where you walk when only the left stick is used.
                aim = mv.normalize() * STICK_AIM_DISTANCE;
            }
        }
    }

    pack(mv, aim, fire, dash)
}

/// Keyboard and mouse buttons: (move, arrow-key aim, fire, dash).
///
/// WASD moves. The arrow keys are a second stick: hold one to aim that way
/// and fire. That keeps the game playable on laptops whose touchpad switches
/// off while keys are held (a common default).
fn keyboard(
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    ui_wants_pointer: bool,
) -> (Vec2, Vec2, bool, bool) {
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
    let dash =
        keys.any_pressed([KeyCode::Space, KeyCode::ShiftLeft]) || mouse.pressed(MouseButton::Right);
    (mv, arrows, fire, dash)
}

pub fn pack(mv: Vec2, aim: Vec2, fire: bool, dash: bool) -> Input {
    let mv = mv.clamp_length_max(1.0);
    Input {
        move_x: (mv.x * 127.0).round() as i8,
        move_y: (mv.y * 127.0).round() as i8,
        buttons: if fire { buttons::FIRE } else { 0 } | if dash { buttons::DASH } else { 0 },
        aim_x: aim.x.clamp(-32000.0, 32000.0) as i16,
        aim_y: aim.y.clamp(-32000.0, 32000.0) as i16,
    }
}

/// A wandering, always-firing stand-in player for automated tests.
pub fn bot(t: f32, seed: f32) -> Input {
    let a = t * 0.7 + seed;
    let mv = Vec2::new(a.cos(), (a * 1.3).sin());
    let aim = Vec2::new((t * 2.1 + seed).cos(), (t * 2.1 + seed).sin()) * 300.0;
    pack(mv, aim, true, (t * 0.5).fract() < 0.02)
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
