//! Turns keyboard, mouse, gamepad and touch state into the game's 8-byte
//! [`Input`], through the player's control bindings.

use bevy::prelude::*;
use mehfil_abi::{Input, buttons};

use crate::controls::{Binding, CastMode, Control, Device, Live, Part, Stick};
use crate::touch::{Layout, TouchState};

use crate::touch::STICK_AIM_DISTANCE;

/// Whether a control is held. Mouse buttons don't count while the pointer
/// is over the interface.
fn down(
    c: Control,
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    gamepads: &Query<&Gamepad>,
    ui_wants_pointer: bool,
) -> bool {
    match c {
        Control::Key(k) => keys.pressed(k),
        Control::Mouse(m) => !ui_wants_pointer && mouse.pressed(m),
        Control::Pad(b) => gamepads.iter().any(|g| g.pressed(b)),
    }
}

/// Up, down, left and right of a stick binding, from one device's controls.
fn dirs(b: &Binding, device: Device, held: &dyn Fn(Control) -> bool) -> Vec2 {
    let on = |i: usize| b.get(Part::Dir(i), device).iter().any(|&c| held(c)) as i32 as f32;
    Vec2::new(on(3) - on(2), on(0) - on(1))
}

/// Keyboard and mouse, then gamepad, then touch, through the game's
/// bindings (`live`) and touch layout.
#[allow(clippy::too_many_arguments)]
pub fn gather(
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    touches: &Touches,
    window: Option<&Window>,
    gamepads: &Query<&Gamepad>,
    cam_height: f32,
    ui_wants_pointer: bool,
    live: &Live,
    touch: Option<(&mut TouchState, &Layout, CastMode)>,
) -> Input {
    let held = |c: Control| down(c, keys, mouse, gamepads, ui_wants_pointer);
    let mut mv = Vec2::ZERO;
    let mut aim = Vec2::ZERO;
    let mut fire = false;
    let mut bits = 0u16;
    let dz = live.deadzone;
    let pad_stick = |s: Stick| -> Vec2 {
        let mut best = Vec2::ZERO;
        for g in gamepads.iter() {
            let v = match s {
                Stick::Left => g.left_stick(),
                Stick::Right => g.right_stick(),
                Stick::None => Vec2::ZERO,
            };
            if v.length() > best.length() {
                best = v;
            }
        }
        best
    };

    if let Some(b) = &live.mv {
        let k = dirs(b, Device::Keys, &held) + dirs(b, Device::Pad, &held);
        if k != Vec2::ZERO {
            mv = k;
        }
        let st = pad_stick(b.stick);
        if st.length() > dz {
            mv = st;
        }
    }

    if let Some(b) = &live.aim {
        // The camera is centred on the local player, so aim is the cursor's
        // offset from the window centre, converted to world units.
        if b.mouse
            && let Some(w) = window
            && let Some(cursor) = w.cursor_position()
        {
            let centre = Vec2::new(w.width(), w.height()) / 2.0;
            let world_per_px = cam_height / w.height().max(1.0);
            aim = (cursor - centre) * world_per_px;
            aim.y = -aim.y;
        }
        let k = dirs(b, Device::Keys, &held);
        if k != Vec2::ZERO {
            aim = k.normalize() * STICK_AIM_DISTANCE;
            fire |= b.keys_fire;
        }
        let p = dirs(b, Device::Pad, &held);
        let st = pad_stick(b.stick);
        if st.length() > dz + 0.1 {
            aim = st.normalize() * STICK_AIM_DISTANCE;
            fire |= b.stick_fires;
        } else if p != Vec2::ZERO {
            aim = p.normalize() * STICK_AIM_DISTANCE;
            fire |= b.stick_fires;
        }
    }

    for (mask, b) in &live.buttons {
        if b.keys.iter().chain(&b.pad).any(|&c| held(c)) {
            bits |= mask;
        }
    }

    // Touch: while any finger is down, touch decides everything (Android
    // may also mirror touches as mouse events).
    if let Some((state, layout, mode)) = touch {
        let out = state.update(&crate::touch::fingers(touches), layout, mode);
        if out.active {
            mv = out.mv;
            fire = out.fire;
            bits = out.bits;
            match out.aim {
                Some(a) => aim = a,
                // Face where you walk when only the move stick is used.
                None if mv.length() > 0.1 => aim = mv.normalize() * STICK_AIM_DISTANCE,
                None => {}
            }
        }
    }

    pack(mv, aim, fire, bits)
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
    use crate::controls::{Controls, legacy_actions};

    fn held(codes: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut k = ButtonInput::default();
        for c in codes {
            k.press(*c);
        }
        k
    }

    /// Keyboard only, through the default bindings of the original layout.
    fn keyboard(codes: &[KeyCode], live: &Live) -> Input {
        let mut app = App::new();
        app.world_mut().spawn_empty();
        let keys = held(codes);
        let mouse = ButtonInput::default();
        let touches = Touches::default();
        let mut state = bevy::ecs::system::SystemState::<Query<&Gamepad>>::new(app.world_mut());
        let pads = state.get(app.world()).unwrap();
        gather(
            &keys, &mouse, &touches, None, &pads, 800.0, false, live, None,
        )
    }

    fn defaults() -> Live {
        Controls::default().live("g", &legacy_actions())
    }

    #[test]
    fn skill_keys_set_their_bits() {
        let i = keyboard(&[KeyCode::KeyQ, KeyCode::KeyR], &defaults());
        assert_eq!(i.buttons, buttons::SKILL_2 | buttons::SKILL_4);
        let i = keyboard(&[KeyCode::ShiftLeft], &defaults());
        assert_eq!(i.buttons, buttons::DASH);
    }

    #[test]
    fn wasd_moves_and_arrows_aim_and_fire() {
        let i = keyboard(
            &[KeyCode::KeyW, KeyCode::KeyD, KeyCode::ArrowLeft],
            &defaults(),
        );
        assert!(i.move_x > 80 && i.move_y > 80);
        assert!(i.aim_x < 0 && i.aim_y == 0);
        assert_eq!(i.buttons, buttons::FIRE);
        // Arrows alone don't move the player.
        let i = keyboard(&[KeyCode::ArrowUp], &defaults());
        assert_eq!((i.move_x, i.move_y), (0, 0));
    }

    #[test]
    fn rebound_keys_take_effect() {
        let mut c = Controls::default();
        let actions = legacy_actions();
        let cap = |action: &str, part| crate::controls::Capture {
            scope: crate::controls::Scope::Game("g".into()),
            action: action.into(),
            part,
            device: Device::Keys,
            slot: 0,
        };
        c.assign(
            &actions,
            &cap("skill2", Part::Whole),
            Control::Key(KeyCode::KeyG),
        );
        c.assign(
            &actions,
            &cap("move", Part::Dir(0)),
            Control::Key(KeyCode::KeyI),
        );
        let live = c.live("g", &actions);
        assert_eq!(keyboard(&[KeyCode::KeyG], &live).buttons, buttons::SKILL_2);
        assert_eq!(keyboard(&[KeyCode::KeyQ], &live).buttons, 0);
        assert!(keyboard(&[KeyCode::KeyI], &live).move_y > 100);
        assert_eq!(keyboard(&[KeyCode::KeyW], &live).move_y, 0);
    }
}
