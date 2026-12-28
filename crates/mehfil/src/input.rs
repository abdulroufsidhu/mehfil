//! Turns keyboard, mouse and gamepad state into the game's 8-byte [`Input`].

use bevy::prelude::*;
use mehfil_abi::{Input, buttons};

/// World units from the player that a fully pushed right stick aims at.
const STICK_AIM_DISTANCE: f32 = 300.0;

pub fn gather(
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    window: Option<&Window>,
    gamepads: &Query<&Gamepad>,
    cam_height: f32,
    ui_wants_pointer: bool,
) -> Input {
    let mut mv = Vec2::ZERO;
    if keys.any_pressed([KeyCode::KeyW, KeyCode::ArrowUp]) {
        mv.y += 1.0;
    }
    if keys.any_pressed([KeyCode::KeyS, KeyCode::ArrowDown]) {
        mv.y -= 1.0;
    }
    if keys.any_pressed([KeyCode::KeyD, KeyCode::ArrowRight]) {
        mv.x += 1.0;
    }
    if keys.any_pressed([KeyCode::KeyA, KeyCode::ArrowLeft]) {
        mv.x -= 1.0;
    }
    let mut fire = !ui_wants_pointer && mouse.pressed(MouseButton::Left);
    let mut dash =
        keys.any_pressed([KeyCode::Space, KeyCode::ShiftLeft]) || mouse.pressed(MouseButton::Right);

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

    pack(mv, aim, fire, dash)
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
