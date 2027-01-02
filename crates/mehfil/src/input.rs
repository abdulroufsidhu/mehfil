//! Turns keyboard, mouse, gamepad and touch state into the game's 8-byte
//! [`Input`], through the player's control bindings.

use bevy::prelude::*;
use mehfil_abi::{Input, buttons};

use crate::controls::{Binding, Control, Device, Live, Part, Stick};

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
/// bindings (`live`). `skills` lists the skill buttons the game shows, for
/// the touch layout.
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
    live: &Live,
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

    // Touch: twin virtual sticks. While any finger is down, touch decides
    // everything (Android may also mirror touches as mouse events).
    if let Some(w) = window {
        let roles = touch_roles(touches, w, &touch_buttons(w, skills));
        if !roles.is_empty() {
            mv = Vec2::ZERO;
            fire = false;
            bits = 0;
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
                    TouchRole::Button(bit) => bits |= bit,
                }
            }
            if !aimed && mv.length() > 0.1 {
                // Face where you walk when only the left stick is used.
                aim = mv.normalize() * STICK_AIM_DISTANCE;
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
            &keys,
            &mouse,
            &touches,
            None,
            &pads,
            800.0,
            false,
            &[],
            live,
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
