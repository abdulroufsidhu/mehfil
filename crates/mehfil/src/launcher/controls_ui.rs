//! The controls editor (Settings shows it for every game; the in-match menu
//! shows it for the game being played) and the in-match menu itself.

use super::*;
use crate::controls::{
    ActionDecl, ActionKind, Binding, Capture, DIR_NAMES, Device, Part, Scope, Source, slots,
};

/// In-match menu pages.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Main,
    Controls,
}

#[derive(Clone, Copy, PartialEq)]
enum Chip {
    Set,
    Empty,
    Capturing,
}

/// One bound control, or an empty slot. Returns (activated, hovered).
fn chip(ui: &mut Ui, v: &mut View, w: f32, label: &str, state: Chip) -> (bool, bool) {
    let s = v.s;
    let h = if v.touch {
        (34.0 * s).max(MIN_TOUCH)
    } else {
        34.0 * s
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();
    let (fill, fg, stroke) = match state {
        Chip::Capturing => (BLUE_DARK, Color32::WHITE, Stroke::new(2.0 * s, BLUE)),
        Chip::Empty => (
            if hovered {
                SURFACE_HI
            } else {
                Color32::TRANSPARENT
            },
            MUTED,
            Stroke::new(1.0, BORDER),
        ),
        Chip::Set => (
            if hovered { SURFACE_HI } else { BUTTON },
            TEXT,
            Stroke::new(1.0, BORDER),
        ),
    };
    ui.painter().rect(
        rect,
        CornerRadius::same((8.0 * s) as u8),
        fill,
        stroke,
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        bold(14.0 * s),
        fg,
    );
    (v.focus.item(ui, &resp, false, s), hovered)
}

/// Which columns to show: keyboard and mouse, gamepad.
fn columns(p: &Platform) -> (bool, bool) {
    let keys = !p.touch_seen || p.keyboard_seen;
    let pad = p.pad_seen || !p.touch_seen;
    (keys, pad)
}

/// A change to one action's binding, applied after the table is drawn.
type Edit = Box<dyn FnOnce(&mut Binding)>;

struct Row<'a> {
    scope: &'a Scope,
    action: &'a ActionDecl,
    binding: &'a Binding,
    part: Part,
}

/// The chips of one part of a binding, for one device.
fn chips(ui: &mut Ui, p: &mut Platform, v: &mut View, row: &Row, device: Device) {
    let s = v.s;
    let w = match device {
        Device::Keys => 104.0 * s,
        Device::Pad => 88.0 * s,
    };
    let list = row.binding.get(row.part, device);
    // Filled slots, then one empty slot to add another, up to the limit.
    let shown = (list.len() + 1).min(slots(row.part, device));
    for slot in 0..shown {
        let me = Capture {
            scope: row.scope.clone(),
            action: row.action.id.clone(),
            part: row.part,
            device,
            slot,
        };
        let capturing = p.capture.as_ref() == Some(&me);
        let (label, state) = if capturing {
            (
                if device == Device::Keys {
                    "Press a key"
                } else {
                    "Press a button"
                },
                Chip::Capturing,
            )
        } else if let Some(c) = list.get(slot) {
            (c.label(), Chip::Set)
        } else {
            ("+", Chip::Empty)
        };
        let (clicked, hovered) = chip(ui, v, w, label, state);
        if capturing {
            p.capture_hover = hovered;
        } else if clicked {
            p.capture = Some(me);
        }
    }
    // Keep the columns lined up whatever is bound, rows of directions
    // (fewer slots) included.
    let missing = slots(Part::Whole, device) - shown;
    if missing > 0 {
        ui.add_space(missing as f32 * (w + ui.spacing().item_spacing.x));
    }
}

fn name_cell(
    ui: &mut Ui,
    v: &View,
    w: f32,
    name: &str,
    tag: Option<(&str, Color32)>,
    indent: bool,
) {
    let s = v.s;
    let h = if v.touch {
        (34.0 * s).max(MIN_TOUCH)
    } else {
        34.0 * s
    };
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let font = if indent {
        regular(15.0 * s)
    } else {
        bold(16.0 * s)
    };
    let color = if indent { TEXT_2 } else { TEXT };
    match tag {
        Some((t, c)) => {
            ui.painter().text(
                pos2(rect.min.x, rect.center().y + 1.0 * s),
                Align2::LEFT_BOTTOM,
                name,
                font,
                color,
            );
            ui.painter().text(
                pos2(rect.min.x, rect.center().y + 2.0 * s),
                Align2::LEFT_TOP,
                t,
                regular(12.0 * s),
                c,
            );
        }
        None => {
            ui.painter().text(
                pos2(rect.min.x, rect.center().y),
                Align2::LEFT_CENTER,
                name,
                font,
                color,
            );
        }
    }
}

fn toggle(ui: &mut Ui, v: &mut View, label: &str, on: bool) -> bool {
    let s = v.s;
    let text = format!("{label}: {}", if on { "On" } else { "Off" });
    let w = text_width(ui, &text, bold(15.0 * s)) + 32.0 * s;
    button(
        ui,
        v,
        vec2(w, 36.0 * s),
        &text,
        if on {
            Kind::Tab { selected: true }
        } else {
            Kind::Secondary
        },
        false,
    )
}

/// The bindings of `actions` in `scope`, with their names (`names`, same
/// order), for every device this machine has.
pub(super) fn editor(
    ui: &mut Ui,
    p: &mut Platform,
    v: &mut View,
    scope: &Scope,
    actions: &[ActionDecl],
    names: &[String],
) {
    let s = v.s;
    p.capture_hover = false;
    let (show_keys, show_pad) = columns(p);
    if !show_keys && !show_pad {
        body(
            ui,
            s,
            "Connect a keyboard or a gamepad to change its controls here. Touch controls: drag on the left half to move, on the right half to aim and fire, and tap the skill buttons.",
        );
        return;
    }
    if let Some(cap) = p.capture.as_ref().filter(|c| &c.scope == scope) {
        let text = match cap.device {
            Device::Keys => {
                "Press a key, or click the blue box with a mouse button. Esc cancels, Backspace clears."
            }
            Device::Pad => "Press a gamepad button. Start cancels.",
        };
        egui::Frame::new()
            .fill(BLUE_DARK)
            .corner_radius(CornerRadius::same((10.0 * s) as u8))
            .inner_margin(egui::Margin::symmetric((14.0 * s) as i8, (10.0 * s) as i8))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(text)
                        .font(bold(15.0 * s))
                        .color(Color32::WHITE),
                );
            });
    }

    let name_w = if v.class == SizeClass::Narrow {
        120.0 * s
    } else {
        190.0 * s
    };
    let gap = 18.0 * s;
    // Column headings, over the chips below.
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0 * s), Sense::hover());
    let mut x = row.min.x + name_w + 8.0 * s;
    let heading = |ui: &Ui, x: f32, text: &str| {
        ui.painter().text(
            pos2(x, row.center().y),
            Align2::LEFT_CENTER,
            text,
            bold(13.0 * s),
            MUTED,
        );
    };
    if show_keys {
        heading(ui, x, "KEYBOARD & MOUSE");
        x += 3.0 * (104.0 + 8.0) * s + gap - 8.0 * s;
    }
    if show_pad {
        heading(ui, x, "GAMEPAD");
    }

    let mut reset = None;
    let mut edits: Vec<(usize, Edit)> = Vec::new();
    for (i, a) in actions.iter().enumerate() {
        let (b, source) = p.controls.binding(scope, a);
        let own = match scope {
            Scope::Global => source == Source::Global,
            Scope::Game(_) => source == Source::Game,
        };
        let tag = match (scope, source) {
            (_, _) if own => Some(("Changed", BLUE)),
            (Scope::Game(_), Source::Global) => Some(("From Settings", MUTED)),
            _ => None,
        };
        let name = names.get(i).map(String::as_str).unwrap_or(&a.name);
        ui.separator();
        let row_parts: Vec<Part> = match a.kind {
            ActionKind::Button => vec![Part::Whole],
            _ => (0..4).map(Part::Dir).collect(),
        };
        if a.kind != ActionKind::Button {
            ui.horizontal(|ui| {
                name_cell(ui, v, name_w, name, tag, false);
                if own {
                    let w = text_width(ui, "Reset", bold(15.0 * s)) + 28.0 * s;
                    if button(ui, v, vec2(w, 34.0 * s), "Reset", Kind::Secondary, false) {
                        reset = Some(i);
                    }
                }
            });
        }
        for part in row_parts {
            let row = Row {
                scope,
                action: a,
                binding: &b,
                part,
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0 * s, 8.0 * s);
                match part {
                    Part::Whole => name_cell(ui, v, name_w, name, tag, false),
                    Part::Dir(d) => name_cell(ui, v, name_w, DIR_NAMES[d], None, true),
                }
                if show_keys {
                    chips(ui, p, v, &row, Device::Keys);
                    ui.add_space(gap - 8.0 * s);
                }
                if show_pad {
                    chips(ui, p, v, &row, Device::Pad);
                }
                if part == Part::Whole && own {
                    ui.add_space(gap - 8.0 * s);
                    let w = text_width(ui, "Reset", bold(15.0 * s)) + 28.0 * s;
                    if button(ui, v, vec2(w, 34.0 * s), "Reset", Kind::Secondary, false) {
                        reset = Some(i);
                    }
                }
            });
        }
        if a.kind != ActionKind::Button {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0 * s, 8.0 * s);
                ui.add_space(name_w + 8.0 * s);
                if show_pad {
                    let text = format!("Gamepad: {}", b.stick.label());
                    let w = text_width(ui, &text, bold(15.0 * s)) + 32.0 * s;
                    if button(
                        ui,
                        v,
                        vec2(w, 36.0 * s),
                        &text,
                        Kind::Tab { selected: true },
                        false,
                    ) {
                        let next = b.stick.next();
                        edits.push((i, Box::new(move |b| b.stick = next)));
                    }
                }
                if a.kind == ActionKind::Aim {
                    if show_keys {
                        if toggle(ui, v, "Mouse aims", b.mouse) {
                            let on = !b.mouse;
                            edits.push((i, Box::new(move |b| b.mouse = on)));
                        }
                        if toggle(ui, v, "Keys also fire", b.keys_fire) {
                            let on = !b.keys_fire;
                            edits.push((i, Box::new(move |b| b.keys_fire = on)));
                        }
                    }
                    if show_pad && toggle(ui, v, "Stick also fires", b.stick_fires) {
                        let on = !b.stick_fires;
                        edits.push((i, Box::new(move |b| b.stick_fires = on)));
                    }
                }
            });
        }
    }
    for (i, f) in edits {
        p.controls.edit(scope, &actions[i], f);
    }
    if let Some(i) = reset {
        p.controls.reset(scope, &actions[i]);
    }

    ui.separator();
    let label = match scope {
        Scope::Global => "Reset all to defaults",
        Scope::Game(_) => "Reset this game's controls",
    };
    let w = text_width(ui, label, bold(17.0 * s)) + 48.0 * s;
    if button(ui, v, vec2(w, 44.0 * s), label, Kind::Secondary, false) {
        p.capture = None;
        p.controls.reset_all(scope);
    }
}

/// Settings: defaults for every game.
pub(super) fn settings_controls(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    card(ui, s, |ui| {
        ui.label(
            egui::RichText::new("Controls")
                .font(bold(18.0 * s))
                .color(TEXT),
        );
        body(
            ui,
            s,
            "These apply to every game. A game's own controls, from its pause menu (Esc, Start or Back), win over these.",
        );
        if columns(p).1 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0 * s;
                ui.label(
                    egui::RichText::new(format!(
                        "Gamepad stick dead zone: {}%",
                        p.controls.deadzone
                    ))
                    .font(regular(16.0 * s))
                    .color(TEXT_2),
                );
                let dz = p.controls.deadzone;
                if button(ui, v, vec2(44.0 * s, 36.0 * s), "−", Kind::Secondary, false) && dz > 5
                {
                    p.controls.deadzone = dz - 5;
                    p.controls.save();
                }
                if button(ui, v, vec2(44.0 * s, 36.0 * s), "+", Kind::Secondary, false) && dz < 50 {
                    p.controls.deadzone = dz + 5;
                    p.controls.save();
                }
            });
        }
    });
    let actions = crate::controls::global_actions();
    let names: Vec<String> = actions.iter().map(|a| a.name.clone()).collect();
    wide_card(ui, s, |ui| {
        editor(ui, p, v, &Scope::Global, &actions, &names)
    });
}

/// Like [`card`], but wide enough for the controls table.
fn wide_card(ui: &mut Ui, s: f32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(CornerRadius::same((16.0 * s) as u8))
        .inner_margin((24.0 * s) as i8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(1000.0 * s));
            ui.spacing_mut().item_spacing.y = 10.0 * s;
            add(ui);
        });
}

/// The menu over a running match: resume, controls for this game, leave.
pub fn show_menu(ctx: &egui::Context, p: &mut Platform) {
    let Some(page) = p.menu else { return };
    let screen = ctx.content_rect();
    let class = SizeClass::of(screen.width(), screen.height());
    let s = class.scale(screen.width(), screen.height());
    let nav = p.nav;
    let pointer_used = ctx.input(|i| i.pointer.delta().length() > 0.5 || i.pointer.any_pressed());
    let mut focus = std::mem::take(&mut p.focus);
    focus.begin(&nav, pointer_used);
    if p.menu_last != Some(page) {
        p.menu_last = Some(page);
        focus.reset();
    }
    let mut v = View {
        s,
        focus: &mut focus,
        class,
        touch: p.touch_seen,
    };
    let (pad_x, pad_top, pad_bottom) = class.padding(s);
    egui::Area::new(egui::Id::new("match-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_black_alpha(190));
            // The backdrop takes clicks, so none reach the game.
            ui.interact(screen, egui::Id::new("menu-backdrop"), Sense::click());
            let panel = match page {
                Menu::Main => {
                    let size = vec2(
                        (440.0 * s).min(screen.width() - 2.0 * pad_x),
                        (if p.sim.as_ref().is_some_and(|m| m.can_pause()) {
                            300.0
                        } else {
                            336.0
                        } * s)
                            .min(screen.height() - pad_top - pad_bottom),
                    );
                    Rect::from_center_size(screen.center(), size)
                }
                Menu::Controls => {
                    let w = (1060.0 * s).min(screen.width() - 2.0 * pad_x);
                    Rect::from_min_max(
                        pos2(screen.center().x - w / 2.0, screen.min.y + pad_top),
                        pos2(screen.center().x + w / 2.0, screen.max.y - pad_bottom),
                    )
                }
            };
            ui.painter()
                .rect_filled(panel, CornerRadius::same((18.0 * s) as u8), SURFACE);
            let inner = panel.shrink(24.0 * s);
            ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| match page {
                Menu::Main => main_menu(ui, p, &mut v),
                Menu::Controls => {
                    egui::ScrollArea::vertical()
                        .id_salt("menu-controls")
                        .auto_shrink(false)
                        .show(ui, |ui| controls_page(ui, p, &mut v));
                }
            });
        });
    if nav.back {
        p.menu = match page {
            Menu::Controls => Some(Menu::Main),
            Menu::Main => None,
        };
    }
    focus.end(nav.dir);
    p.focus = focus;
}

fn main_menu(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    let can_pause = p.sim.as_ref().is_some_and(|m| m.can_pause());
    ui.spacing_mut().item_spacing.y = 14.0 * s;
    ui.label(
        egui::RichText::new(if can_pause { "Paused" } else { "Menu" })
            .font(bold(32.0 * s))
            .color(TEXT),
    );
    if !can_pause {
        body(ui, s, "The match keeps going while this is open.");
    }
    let w = ui.available_width();
    if button(ui, v, vec2(w, 52.0 * s), "Resume", Kind::Primary, true) {
        p.menu = None;
    }
    if button(ui, v, vec2(w, 52.0 * s), "Controls", Kind::Secondary, false) {
        p.menu = Some(Menu::Controls);
    }
    if button(
        ui,
        v,
        vec2(w, 52.0 * s),
        "Leave match",
        Kind::Secondary,
        false,
    ) {
        p.leave();
    }
}

fn controls_page(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    let Some(sim) = p.sim.as_ref() else { return };
    let game = sim.game.clone();
    let actions = sim.actions.clone();
    // A game that declares no actions gets numbered skills; use the names
    // it shows on its skill bar instead, where it has them.
    let legacy = actions == crate::controls::legacy_actions();
    let names: Vec<String> = actions
        .iter()
        .map(|a| {
            let skill = sim.skills.and_then(|bar| {
                bar.skills[..bar.count as usize]
                    .iter()
                    .find(|k| a.kind == ActionKind::Button && k.button == a.mask())
                    .map(|k| k.name().to_owned())
            });
            match skill {
                Some(n) if legacy => n,
                _ => a.name.clone(),
            }
        })
        .collect();
    let title = p
        .exts
        .iter()
        .find(|e| e.id() == game)
        .map(|e| e.manifest.game.name.clone())
        .unwrap_or_else(|| game.clone());
    ui.spacing_mut().item_spacing.y = 12.0 * s;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0 * s;
        if back_button(ui, v, false) {
            p.menu = Some(Menu::Main);
        }
        ui.label(
            egui::RichText::new(format!("Controls: {title}"))
                .font(bold(28.0 * s))
                .color(TEXT),
        );
    });
    body(
        ui,
        s,
        &format!("Changes here apply to {title} only. Settings has the defaults for every game."),
    );
    editor(ui, p, v, &Scope::Game(game), &actions, &names);
}
