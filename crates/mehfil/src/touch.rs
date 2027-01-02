//! Touch controls: where the on-screen buttons and sticks are, and what the
//! fingers on them do.
//!
//! The left half of the screen moves and the right half aims and fires
//! (swapped for left-handed players); sticks appear under the thumb unless
//! the player fixes them in place. Buttons sit around the bottom corner.
//! Aimed skills ([`Cast::Direction`], [`Cast::Point`]) work like MOBA
//! skills: drag from the button to aim, let go to cast, or drag onto Cancel.
//! A plain tap casts at once, where the player is already aiming.

use std::collections::{BTreeMap, HashMap};

use bevy::prelude::*;

use crate::controls::{Cast, CastMode, Placed, TouchSettings};

/// Virtual stick radius, in logical pixels (before the size setting).
pub const STICK_RADIUS: f32 = 70.0;
/// Touches that start this close to the top are for the on-screen buttons.
pub const BUTTON_BAND: f32 = 110.0;
/// The aim stick fires once pushed this far.
const FIRE_DEADZONE: f32 = 18.0;
/// World units from the player that a fully pushed aim stick aims at.
pub const STICK_AIM_DISTANCE: f32 = 300.0;
/// Render frames an aimed cast holds its button, so at least one game tick
/// sees it whatever the frame rate.
const PULSE_FRAMES: u8 = 6;
/// A drag shorter than this on an aimed skill is a tap.
const TAP_SLOP: f32 = 14.0;

const MAIN_RADIUS: f32 = 52.0;
const SKILL_RADIUS: f32 = 38.0;
const CORNER: f32 = 96.0;
/// Where the buttons after the first sit, from its centre: an arc a thumb
/// resting on it reaches.
const OFFSETS: [Vec2; 7] = [
    Vec2::new(-122.0, 8.0),
    Vec2::new(-92.0, -92.0),
    Vec2::new(8.0, -122.0),
    Vec2::new(-210.0, 14.0),
    Vec2::new(-185.0, -112.0),
    Vec2::new(-112.0, -185.0),
    Vec2::new(14.0, -210.0),
];

/// One on-screen button the game wants.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub bit: u16,
    pub cast: Cast,
    pub range: f32,
    pub label: String,
}

/// One on-screen button, placed.
#[derive(Clone, Debug, PartialEq)]
pub struct Pad {
    pub id: String,
    pub bit: u16,
    pub centre: Vec2,
    pub radius: f32,
    pub cast: Cast,
    pub range: f32,
    pub label: String,
}

/// Everything on screen for touch play.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub size: Vec2,
    pub pads: Vec<Pad>,
    /// Fixed sticks' centres, when the player fixed them.
    pub move_base: Option<Vec2>,
    pub aim_base: Option<Vec2>,
    pub stick_radius: f32,
    pub left_handed: bool,
    /// 0 to 1.
    pub opacity: f32,
    /// Drop an aimed skill here to not cast it.
    pub cancel: (Vec2, f32),
}

/// Default centre of the fixed move and aim sticks.
fn default_base(id: &str, size: Vec2, scale: f32) -> Vec2 {
    match id {
        "move" => Vec2::new(150.0 * scale, size.y - 140.0 * scale),
        _ => Vec2::new(size.x - 350.0 * scale, size.y - 120.0 * scale),
    }
}

/// Lays out `items` on a screen of `size`, from the settings and the
/// player's own placements for this game.
pub fn layout(
    size: Vec2,
    items: &[Item],
    settings: &TouchSettings,
    placed: Option<&BTreeMap<String, Placed>>,
) -> Layout {
    let scale = settings.size.clamp(50, 200) as f32 / 100.0;
    let mirror = |v: Vec2| {
        if settings.left_handed {
            Vec2::new(size.x - v.x, v.y)
        } else {
            v
        }
    };
    let place = |id: &str, default: Vec2, radius: f32| match placed.and_then(|m| m.get(id)) {
        Some(p) => (Vec2::new(p.x * size.x, p.y * size.y), radius * p.size),
        None => (mirror(default), radius),
    };
    let corner = Vec2::new(size.x - CORNER * scale, size.y - CORNER * scale);
    let pads = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let (centre, radius) = if i == 0 {
                (corner, MAIN_RADIUS * scale)
            } else {
                let off = OFFSETS[(i - 1).min(OFFSETS.len() - 1)];
                (corner + off * scale, SKILL_RADIUS * scale)
            };
            let (centre, radius) = place(&it.id, centre, radius);
            Pad {
                id: it.id.clone(),
                bit: it.bit,
                centre,
                radius,
                cast: it.cast,
                range: it.range,
                label: it.label.clone(),
            }
        })
        .collect();
    let stick_radius = STICK_RADIUS * scale;
    let base = |id: &str| place(id, default_base(id, size, scale), stick_radius).0;
    let (move_base, aim_base) = if settings.fixed_sticks {
        (Some(base("move")), Some(base("aim")))
    } else {
        (None, None)
    };
    Layout {
        size,
        pads,
        move_base,
        aim_base,
        stick_radius,
        left_handed: settings.left_handed,
        opacity: settings.opacity.clamp(10, 100) as f32 / 100.0,
        // Up and to the left of the buttons, clear of them on any screen.
        cancel: (mirror(Vec2::new(size.x - 300.0, BUTTON_BAND + 50.0)), 46.0),
    }
}

impl Layout {
    /// The button a touch starting at `at` is on, if any.
    pub fn pad_at(&self, at: Vec2) -> Option<&Pad> {
        self.pads
            .iter()
            .filter(|b| at.distance(b.centre) <= b.radius * 1.25)
            .min_by(|a, b| at.distance(a.centre).total_cmp(&at.distance(b.centre)))
    }

    /// Whether a touch starting at `at` is on the moving side.
    fn moves(&self, at: Vec2) -> bool {
        (at.x < self.size.x / 2.0) != self.left_handed
    }

    pub fn over_cancel(&self, at: Vec2) -> bool {
        at.distance(self.cancel.0) <= self.cancel.1 * 1.3
    }
}

/// An aimed skill being dragged.
#[derive(Clone, Copy, Debug)]
struct Drag {
    bit: u16,
    origin: Vec2,
    cast: Cast,
    range: f32,
    reach: f32,
}

impl Drag {
    /// The aim, in world units from the player (+y up), for a finger at
    /// `at`; `None` while it is still a tap.
    fn aim(&self, at: Vec2) -> Option<Vec2> {
        let d = at - self.origin;
        if d.length() < TAP_SLOP {
            return None;
        }
        let dir = Vec2::new(d.x, -d.y).normalize();
        let range = if self.range > 0.0 {
            self.range
        } else {
            STICK_AIM_DISTANCE
        };
        Some(match self.cast {
            Cast::Point => dir * (range * (d.length() / self.reach).min(1.0)).max(1.0),
            _ => dir * range,
        })
    }
}

/// An aimed skill being dragged, for drawing.
#[derive(Clone, Copy, Debug)]
pub struct CastView {
    pub bit: u16,
    pub cast: Cast,
    pub range: f32,
    /// World units from the player, or `None` while it is a tap.
    pub aim: Option<Vec2>,
    pub cancelling: bool,
}

/// A stick being used, for drawing.
#[derive(Clone, Copy, Debug)]
pub struct StickView {
    pub origin: Vec2,
    pub at: Vec2,
    pub moves: bool,
}

/// What the fingers asked for this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Out {
    /// Any finger down, or a cast still being sent: touch decides.
    pub active: bool,
    pub mv: Vec2,
    /// `None`: the aim stick is not in use.
    pub aim: Option<Vec2>,
    pub fire: bool,
    pub bits: u16,
}

/// What one finger is doing this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Just touched down.
    Pressed,
    Held,
    /// Just lifted.
    Released,
    /// Taken away by the system (a gesture, a notification).
    Canceled,
}

#[derive(Clone, Copy, Debug)]
pub struct Finger {
    pub id: u64,
    pub start: Vec2,
    pub at: Vec2,
    pub phase: Phase,
}

/// This frame's fingers, from Bevy's touch state.
pub fn fingers(t: &Touches) -> Vec<Finger> {
    let f = |x: &bevy::input::touch::Touch, phase| Finger {
        id: x.id(),
        start: x.start_position(),
        at: x.position(),
        phase,
    };
    let mut out: Vec<Finger> = t
        .iter()
        .map(|x| {
            f(
                x,
                if t.just_pressed(x.id()) {
                    Phase::Pressed
                } else {
                    Phase::Held
                },
            )
        })
        .collect();
    out.extend(t.iter_just_released().map(|x| f(x, Phase::Released)));
    out.extend(t.iter_just_canceled().map(|x| f(x, Phase::Canceled)));
    out
}

#[derive(Default)]
pub struct TouchState {
    drags: HashMap<u64, Drag>,
    pulses: Vec<(u16, u8, Option<Vec2>)>,
    /// This frame's casts and sticks, for drawing.
    pub casts: Vec<CastView>,
    pub sticks: Vec<StickView>,
    /// Buttons held this frame.
    pub held: u16,
}

impl TouchState {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, fingers: &[Finger], layout: &Layout, mode: CastMode) -> Out {
        let mut out = Out::default();
        self.casts.clear();
        self.sticks.clear();

        for t in fingers {
            match t.phase {
                Phase::Pressed if t.start.y > BUTTON_BAND => {
                    if let Some(p) = layout.pad_at(t.start)
                        && p.cast != Cast::Tap
                        && mode == CastMode::Aim
                    {
                        self.drags.insert(
                            t.id,
                            Drag {
                                bit: p.bit,
                                origin: t.start,
                                cast: p.cast,
                                range: p.range,
                                reach: p.radius * 2.4,
                            },
                        );
                    }
                }
                Phase::Canceled => {
                    self.drags.remove(&t.id);
                }
                Phase::Released => {
                    if let Some(d) = self.drags.remove(&t.id)
                        && !layout.over_cancel(t.at)
                    {
                        self.pulses.push((d.bit, PULSE_FRAMES, d.aim(t.at)));
                    }
                }
                _ => {}
            }
        }

        let mut aimed = false;
        for t in fingers {
            if !matches!(t.phase, Phase::Pressed | Phase::Held) {
                continue;
            }
            let (start, at) = (t.start, t.at);
            if start.y <= BUTTON_BAND {
                continue;
            }
            out.active = true;
            if let Some(d) = self.drags.get(&t.id) {
                let aim = d.aim(at);
                if let Some(a) = aim {
                    out.aim = Some(a);
                    aimed = true;
                }
                self.casts.push(CastView {
                    bit: d.bit,
                    cast: d.cast,
                    range: d.range,
                    aim,
                    cancelling: layout.over_cancel(at),
                });
                continue;
            }
            if let Some(p) = layout.pad_at(start) {
                out.bits |= p.bit;
                continue;
            }
            let moves = layout.moves(start);
            let base = if moves {
                layout.move_base
            } else {
                layout.aim_base
            };
            // A fixed stick is centred where it sits; a touch elsewhere on
            // its side still works, as a floating stick.
            let origin = base
                .filter(|b| start.distance(*b) <= layout.stick_radius * 1.8)
                .unwrap_or(start);
            let d = at - origin;
            self.sticks.push(StickView { origin, at, moves });
            if moves {
                out.mv = Vec2::new(d.x, -d.y) / layout.stick_radius;
            } else {
                if d.length() > 4.0 && !aimed {
                    out.aim = Some(Vec2::new(d.x, -d.y).normalize() * STICK_AIM_DISTANCE);
                }
                out.fire |= d.length() > FIRE_DEADZONE;
            }
        }

        // Casts just let go: their button, and their aim, for a few frames.
        for (bit, frames, aim) in &mut self.pulses {
            out.active = true;
            out.bits |= *bit;
            if let Some(a) = aim {
                out.aim = Some(*a);
                // Don't shoot while a cast is going out.
                out.fire = false;
            }
            *frames -= 1;
        }
        self.pulses.retain(|p| p.1 > 0);
        if !self.casts.is_empty() {
            out.fire = false;
        }
        self.held = out.bits;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item> {
        ["dash", "grenade", "shockwave", "adrenaline"]
            .iter()
            .enumerate()
            .map(|(i, id)| Item {
                id: id.to_string(),
                bit: 1 << (i + 1),
                cast: if *id == "grenade" {
                    Cast::Point
                } else {
                    Cast::Tap
                },
                range: if *id == "grenade" { 560.0 } else { 0.0 },
                label: id.to_string(),
            })
            .collect()
    }

    fn screen() -> Vec2 {
        Vec2::new(1280.0, 720.0)
    }

    /// Replays fingers over frames: each frame lists (id, phase, start, at).
    struct Sim {
        st: TouchState,
        l: Layout,
    }

    impl Sim {
        fn frame(&mut self, f: &[(u64, Phase, Vec2, Vec2)], mode: CastMode) -> Out {
            let fingers: Vec<Finger> = f
                .iter()
                .map(|&(id, phase, start, at)| Finger {
                    id,
                    start,
                    at,
                    phase,
                })
                .collect();
            self.st.update(&fingers, &self.l, mode)
        }
    }
    #[test]
    fn buttons_never_overlap_and_mirror_for_left_hands() {
        let s = TouchSettings::default();
        let l = layout(screen(), &items(), &s, None);
        for (i, a) in l.pads.iter().enumerate() {
            for b in &l.pads[i + 1..] {
                assert!(a.centre.distance(b.centre) > a.radius + b.radius);
            }
        }
        let left = layout(
            screen(),
            &items(),
            &TouchSettings {
                left_handed: true,
                ..s.clone()
            },
            None,
        );
        assert!((left.pads[0].centre.x - (1280.0 - l.pads[0].centre.x)).abs() < 0.01);
        // A placed button goes where the player put it.
        let mut placed = BTreeMap::new();
        placed.insert(
            "grenade".to_string(),
            Placed {
                x: 0.5,
                y: 0.5,
                size: 1.5,
            },
        );
        let moved = layout(screen(), &items(), &s, Some(&placed));
        assert_eq!(moved.pads[1].centre, Vec2::new(640.0, 360.0));
        assert!((moved.pads[1].radius - SKILL_RADIUS * 1.5).abs() < 0.01);
    }

    #[test]
    fn drag_to_aim_casts_on_release_and_cancel_drops_it() {
        use Phase::*;
        let l = layout(screen(), &items(), &TouchSettings::default(), None);
        let g = l.pads[1].centre;
        let cancel = l.cancel.0;
        let up = g + Vec2::new(0.0, -200.0);
        let mut s = Sim {
            st: TouchState::default(),
            l,
        };
        let aim = CastMode::Aim;

        assert_eq!(
            s.frame(&[(1, Pressed, g, g)], aim).bits,
            0,
            "nothing cast while aiming"
        );
        let o = s.frame(&[(1, Held, g, up)], aim);
        let a = o.aim.unwrap();
        assert!(
            a.y > 500.0 && a.x.abs() < 1.0,
            "a full drag reaches the range: {a}"
        );
        assert_eq!(s.st.casts.len(), 1);
        let o = s.frame(&[(1, Released, g, up)], aim);
        assert_eq!(o.bits, 1 << 2, "cast on release");
        assert!(o.aim.unwrap().y > 500.0);
        for _ in 1..PULSE_FRAMES {
            s.frame(&[], aim);
        }
        assert_eq!(s.frame(&[], aim).bits, 0, "then let go");

        // Dropped on Cancel: nothing.
        s.frame(&[(2, Pressed, g, g)], aim);
        let o = s.frame(&[(2, Held, g, cancel)], aim);
        assert!(o.bits == 0 && s.st.casts[0].cancelling);
        assert_eq!(s.frame(&[(2, Released, g, cancel)], aim).bits, 0);
        assert_eq!(s.frame(&[], aim).bits, 0);

        // A tap casts where the player already aims (no aim of its own).
        s.frame(&[(3, Pressed, g, g)], aim);
        let o = s.frame(&[(3, Released, g, g)], aim);
        assert_eq!(o.bits, 1 << 2);
        assert!(o.aim.is_none());
        for _ in 1..PULSE_FRAMES {
            s.frame(&[], aim);
        }

        // Quick cast: pressed while held, like any button.
        assert_eq!(s.frame(&[(4, Pressed, g, g)], CastMode::Quick).bits, 1 << 2);
    }

    #[test]
    fn sides_move_and_aim() {
        use Phase::*;
        let l = layout(screen(), &items(), &TouchSettings::default(), None);
        let mut s = Sim {
            st: TouchState::default(),
            l,
        };
        let (m, a) = (Vec2::new(200.0, 500.0), Vec2::new(700.0, 400.0));
        let o = s.frame(
            &[
                (1, Held, m, m + Vec2::new(70.0, 0.0)),
                (2, Held, a, a + Vec2::new(0.0, -70.0)),
            ],
            CastMode::Aim,
        );
        assert!(o.mv.x > 0.9 && o.mv.y.abs() < 0.01);
        assert!(o.aim.unwrap().y > 0.0 && o.fire);
        // Left-handed: the sides swap (clear of the buttons, now on the left).
        let m = Vec2::new(420.0, 380.0);
        let mut left = Sim {
            st: TouchState::default(),
            l: layout(
                screen(),
                &items(),
                &TouchSettings {
                    left_handed: true,
                    ..Default::default()
                },
                None,
            ),
        };
        let o = left.frame(&[(1, Held, m, m + Vec2::new(70.0, 0.0))], CastMode::Aim);
        assert!(o.mv == Vec2::ZERO && o.fire);
    }
}
