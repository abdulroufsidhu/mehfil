//! The platform's own screens: library, lobby, in-game overlay, network stats.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};
use egui::{Align2, Color32, FontId, RichText, Stroke};
use mehfil_abi::{Skill, anchor};
use mehfil_net::mesh::Policy;

use crate::render::{OUTLINE_ENEMY, OUTLINE_SELF};
use crate::{Platform, Screen};

const ACCENT: Color32 = Color32::from_rgb(0x4f, 0x9d, 0xff);
const MUTED: Color32 = Color32::from_rgb(0x94, 0xa3, 0xb8);
const PANEL: Color32 = Color32::from_rgb(0x17, 0x1a, 0x23);
const GOLD: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24);

fn c32(c: u32) -> Color32 {
    Color32::from_rgba_unmultiplied((c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub fn setup_style() {}

fn apply_style(ctx: &egui::Context) {
    // A tap is a press and a release. On a slow frame (a weak phone, a big
    // horde spawning) the release can arrive well after egui's default 0.8 s
    // limit and the tap would be lost. Nothing here uses long-press.
    ctx.options_mut(|o| o.input_options.max_click_duration = 3.0);
    crate::launcher::install_fonts(ctx);
    let mut style = (*ctx.global_style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = Color32::from_rgb(0x0f, 0x11, 0x17);
    style.visuals.selection.bg_fill = ACCENT.linear_multiply(0.6);
    style.visuals.widgets.inactive.corner_radius = 6.0.into();
    style.visuals.widgets.hovered.corner_radius = 6.0.into();
    style.visuals.widgets.active.corner_radius = 6.0.into();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    for (text_style, size) in [
        (egui::TextStyle::Body, 15.0),
        (egui::TextStyle::Button, 15.0),
        (egui::TextStyle::Heading, 24.0),
        (egui::TextStyle::Small, 12.0),
        (egui::TextStyle::Monospace, 13.0),
    ] {
        if let Some(f) = style.text_styles.get_mut(&text_style) {
            f.size = size;
        }
    }
    ctx.set_global_style(style);
}

pub fn ui_system(
    mut contexts: EguiContexts,
    mut p: NonSendMut<Platform>,
    windows: Query<&Window, With<PrimaryWindow>>,
    touches: Res<Touches>,
    mut styled: Local<bool>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if !*styled {
        apply_style(ctx);
        *styled = true;
    }
    let p = &mut *p;
    if !crate::launcher::fonts_ready(ctx) {
        // Fonts take effect from the next frame; draw no text before then.
        ctx.request_repaint();
        return Ok(());
    }
    match p.screen {
        Screen::Library | Screen::Lobby => crate::launcher::show(ctx, p),
        Screen::Playing => {
            if let Ok(w) = windows.single() {
                hud(ctx, p, w);
                end_panel(ctx, p, w);
                if p.touch_seen {
                    touch_overlay(ctx, w, &touches, p);
                    touch_buttons(ctx, p);
                } else {
                    skill_bar(ctx, p, w);
                }
            }
        }
    }
    if p.show_net {
        net_window(ctx, p);
    }
    if let Some(n) = p.notice.clone() {
        egui::Window::new("Notice")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -24.0])
            .show(ctx, |ui| {
                ui.label(n);
                if ui.button("OK").clicked() {
                    p.notice = None;
                }
            });
    }
    Ok(())
}

/// The end of a match: score, high-score table, play again or leave.
fn end_panel(ctx: &egui::Context, p: &mut Platform, window: &Window) {
    let Some(o) = p.sim.as_ref().and_then(|s| s.outcome.as_ref()) else {
        return;
    };
    let (w_px, h_px) = (window.width(), window.height());
    let s = (h_px / 900.0).clamp(0.7, 2.0);
    let width = (440.0 * s).min(w_px - 32.0);
    let rows = if h_px < 600.0 { 3 } else { 5 };
    let (result, rank, stat_name) = (o.result, o.rank, o.stat_name.clone());
    let top: Vec<_> = o.top.iter().take(rows).cloned().collect();
    let best = o.top.first().map(|e| e.score);
    let replay = p.can_replay();
    let touch = p.touch_seen;
    let mut action = None;
    egui::Area::new(egui::Id::new("end-panel"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2((w_px - width) / 2.0, h_px / 2.0 - 100.0 * s))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(0x17, 0x1a, 0x23, 240))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x34, 0x3a, 0x4a)))
                .corner_radius(18.0 * s)
                .inner_margin(22.0 * s)
                .show(ui, |ui| {
                    ui.set_width(width - 44.0 * s);
                    ui.spacing_mut().item_spacing.y = 8.0 * s;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(crate::launcher::group_digits(result.score))
                                .font(bold(40.0 * s))
                                .color(Color32::WHITE),
                        );
                        if let Some(name) = &stat_name {
                            ui.add_space(8.0 * s);
                            ui.label(
                                RichText::new(format!("{name} {}", result.stat))
                                    .font(FontId::proportional(18.0 * s))
                                    .color(MUTED),
                            );
                        }
                    });
                    let (line, color) = match (rank, best) {
                        (Some(0), _) => ("New high score!".to_owned(), GOLD),
                        (Some(n), _) => (format!("#{} on this device", n + 1), ACCENT),
                        (None, Some(b)) => {
                            (format!("Best {}", crate::launcher::group_digits(b)), MUTED)
                        }
                        (None, None) => (String::new(), MUTED),
                    };
                    if !line.is_empty() {
                        ui.label(RichText::new(line).font(bold(18.0 * s)).color(color));
                    }
                    if !top.is_empty() {
                        ui.add_space(4.0 * s);
                        for (i, e) in top.iter().enumerate() {
                            let mine = rank == Some(i);
                            let c = if mine {
                                ACCENT
                            } else {
                                Color32::from_gray(210)
                            };
                            let font = if mine {
                                bold(16.0 * s)
                            } else {
                                FontId::proportional(16.0 * s)
                            };
                            ui.horizontal(|ui| {
                                let row = ui.available_width();
                                let cell =
                                    |ui: &mut egui::Ui, w: f32, text: String, right: bool| {
                                        let layout = if right {
                                            egui::Layout::right_to_left(egui::Align::Center)
                                        } else {
                                            egui::Layout::left_to_right(egui::Align::Center)
                                        };
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(w, 22.0 * s),
                                            layout,
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(text)
                                                            .font(font.clone())
                                                            .color(c),
                                                    )
                                                    .truncate(),
                                                )
                                            },
                                        );
                                    };
                                cell(ui, row * 0.1, format!("{}", i + 1), false);
                                cell(ui, row * 0.42, e.name.clone(), false);
                                cell(ui, row * 0.24, crate::launcher::group_digits(e.score), true);
                                let stat = match &stat_name {
                                    Some(n) => format!("{n} {}", e.stat),
                                    None => String::new(),
                                };
                                cell(ui, row * 0.2, stat, true);
                            });
                        }
                    }
                    ui.add_space(8.0 * s);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0 * s;
                        let size = egui::vec2(150.0 * s, 46.0 * s);
                        if replay {
                            let b = egui::Button::new(
                                RichText::new("Play again")
                                    .font(bold(17.0 * s))
                                    .color(Color32::from_rgb(0x0b, 0x12, 0x20)),
                            )
                            .fill(ACCENT)
                            .min_size(size)
                            .corner_radius(12.0 * s);
                            if ui.add(b).clicked() {
                                action = Some(true);
                            }
                        }
                        let b = egui::Button::new(RichText::new("Leave").font(bold(17.0 * s)))
                            .min_size(size)
                            .corner_radius(12.0 * s);
                        if ui.add(b).clicked() {
                            action = Some(false);
                        }
                        if !touch {
                            ui.label(
                                RichText::new(if replay {
                                    "Enter / Start: again   Esc: leave"
                                } else {
                                    "Esc: leave"
                                })
                                .font(FontId::proportional(13.0 * s))
                                .color(MUTED),
                            );
                        }
                    });
                });
        });
    match action {
        Some(true) => p.replay(),
        Some(false) => p.leave(),
        None => {}
    }
}

fn bold(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("bold".into()))
}

/// Draws the game's text commands, plus the platform's own status line.
fn hud(ctx: &egui::Context, p: &mut Platform, window: &Window) {
    let Some(sim) = &p.sim else { return };
    let h = sim.vm.frame.header;
    let (w_px, h_px) = (window.width(), window.height());
    let scale = (h_px / 900.0).clamp(0.7, 2.0);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("game-text"),
    ));
    let margin = 18.0;
    for t in &sim.vm.frame.texts {
        let size = t.size * scale;
        let (pos, align) = match t.anchor {
            anchor::WORLD => {
                let k = h_px / h.cam_height.max(1.0);
                (
                    egui::pos2(
                        (t.x - h.cam_x) * k + w_px / 2.0,
                        h_px / 2.0 - (t.y - h.cam_y) * k,
                    ),
                    Align2::CENTER_BOTTOM,
                )
            }
            anchor::TOP_LEFT => (egui::pos2(margin, margin), Align2::LEFT_TOP),
            anchor::TOP_CENTER => (egui::pos2(w_px / 2.0, margin), Align2::CENTER_TOP),
            anchor::TOP_RIGHT => (egui::pos2(w_px - margin, margin), Align2::RIGHT_TOP),
            anchor::BOTTOM_CENTER => (egui::pos2(w_px / 2.0, h_px - margin), Align2::CENTER_BOTTOM),
            _ => (egui::pos2(w_px / 2.0, h_px / 2.0), Align2::CENTER_CENTER),
        };
        // Screen-anchored text may be offset from its anchor.
        let pos = if t.anchor == anchor::WORLD {
            pos
        } else {
            pos + egui::vec2(t.x, t.y) * scale
        };
        painter.text(
            pos,
            align,
            t.as_str(),
            FontId::proportional(size),
            c32(t.color),
        );
    }
    let status = if !sim.stats.status.is_empty() {
        sim.stats.status.clone()
    } else if p.touch_seen {
        String::new()
    } else {
        "F3 network · Esc leave".to_owned()
    };
    painter.text(
        egui::pos2(w_px / 2.0, h_px - 12.0),
        Align2::CENTER_BOTTOM,
        status,
        FontId::proportional(13.0),
        MUTED,
    );

    if let Some(c) = p.crosshair {
        let fg = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("crosshair"),
        ));
        let c = egui::pos2(c.x, c.y);
        let col = c32(OUTLINE_SELF);
        let shadow = egui::Stroke::new(4.0, Color32::from_black_alpha(140));
        let line = egui::Stroke::new(2.0, col);
        for stroke in [shadow, line] {
            fg.circle_stroke(c, 9.0, stroke);
            for d in [
                egui::vec2(1.0, 0.0),
                egui::vec2(-1.0, 0.0),
                egui::vec2(0.0, 1.0),
                egui::vec2(0.0, -1.0),
            ] {
                fg.line_segment([c + d * 13.0, c + d * 19.0], stroke);
            }
        }
    }
}

/// Buttons for what a keyboard does on desktop: leave, network stats.
fn touch_buttons(ctx: &egui::Context, p: &mut Platform) {
    egui::Area::new(egui::Id::new("touch-buttons"))
        .anchor(Align2::LEFT_TOP, [16.0, 56.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Leave").clicked() {
                    p.leave();
                }
                if ui.selectable_label(p.show_net, "Network").clicked() {
                    p.show_net = !p.show_net;
                }
            });
        });
}

/// The virtual sticks, and the action buttons with their cooldowns.
fn touch_overlay(ctx: &egui::Context, window: &Window, touches: &Touches, p: &Platform) {
    use crate::input::{STICK_RADIUS, TouchRole, touch_buttons, touch_roles};
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("touch"),
    ));
    let ring = Color32::from_rgba_unmultiplied(255, 255, 255, 50);
    let bar = p.sim.as_ref().and_then(|s| s.skills);
    let skills: Vec<Skill> = bar
        .map(|b| b.skills[..b.count as usize].to_vec())
        .unwrap_or_default();
    let bits: Vec<u16> = skills.iter().map(|s| s.button).collect();
    let pads = touch_buttons(window, &bits);
    let roles = touch_roles(touches, window, &pads);
    for pad in &pads {
        let down = roles
            .iter()
            .any(|r| matches!(r, TouchRole::Button(b) if *b == pad.bit));
        let skill = skills.iter().find(|s| s.button == pad.bit);
        let label = skill.map(|s| s.name().to_owned()).unwrap_or("Dash".into());
        skill_disc(
            &painter,
            egui::pos2(pad.centre.x, pad.centre.y),
            pad.radius,
            skill,
            &label,
            down,
        );
    }
    for role in roles {
        let (origin, at, color) = match role {
            TouchRole::Move { origin, at } => (origin, at, c32(OUTLINE_SELF)),
            TouchRole::Aim { origin, at } => (origin, at, c32(OUTLINE_ENEMY)),
            TouchRole::Button(_) => continue,
        };
        let off = (at - origin).clamp_length_max(STICK_RADIUS);
        painter.circle_stroke(
            egui::pos2(origin.x, origin.y),
            STICK_RADIUS,
            Stroke::new(2.0, ring),
        );
        painter.circle_filled(
            egui::pos2(origin.x + off.x, origin.y + off.y),
            26.0,
            color.linear_multiply(0.5),
        );
    }
}

/// How far through its cooldown a skill is: 1 when ready.
fn readiness(s: &Skill) -> f32 {
    if s.cooldown == 0 || s.cooldown_max == 0 {
        1.0
    } else {
        1.0 - s.cooldown as f32 / s.cooldown_max as f32
    }
}

/// Seconds left on a cooldown, as shown on a button.
fn seconds_left(s: &Skill) -> String {
    let secs = s.cooldown as f32 / mehfil_abi::TICK_HZ as f32;
    if secs < 1.0 {
        format!("{secs:.1}")
    } else {
        format!("{}", secs.ceil() as u32)
    }
}

/// A round touch button: a ring that fills as the cooldown runs out.
fn skill_disc(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    skill: Option<&Skill>,
    label: &str,
    down: bool,
) {
    let color = skill.map(|s| c32(s.color)).unwrap_or(Color32::WHITE);
    let ready = skill.map(readiness).unwrap_or(1.0);
    let fill = if down {
        Color32::from_rgba_unmultiplied(255, 255, 255, 70)
    } else if skill.is_some_and(|s| s.active > 0) {
        color.gamma_multiply(0.35)
    } else {
        Color32::from_rgba_unmultiplied(15, 17, 23, 110)
    };
    painter.circle(c, r, fill, Stroke::new(2.0, color.gamma_multiply(0.25)));
    arc(
        painter,
        c,
        r - 2.0,
        ready,
        Stroke::new(
            4.0,
            color.gamma_multiply(if ready >= 1.0 { 0.9 } else { 0.55 }),
        ),
    );
    let text = Color32::from_rgba_unmultiplied(255, 255, 255, if ready >= 1.0 { 210 } else { 120 });
    match skill.filter(|s| s.cooldown > 0) {
        Some(s) => {
            painter.text(
                c,
                Align2::CENTER_CENTER,
                seconds_left(s),
                bold(r * 0.55),
                Color32::WHITE,
            );
        }
        None => {
            // Sized to sit inside the ring, whatever the name.
            let chars = label.chars().count().max(1) as f32;
            let size = (r * 1.6 / (chars * 0.56)).min(if r < 45.0 { 13.0 } else { 15.0 });
            painter.text(
                c,
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(size),
                text,
            );
        }
    }
}

/// An arc from the top, clockwise, covering `frac` of a full turn.
fn arc(painter: &egui::Painter, c: egui::Pos2, r: f32, frac: f32, stroke: Stroke) {
    let frac = frac.clamp(0.0, 1.0);
    if frac <= 0.0 {
        return;
    }
    let steps = (48.0 * frac).ceil().max(2.0) as usize;
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2
                + std::f32::consts::TAU * frac * i as f32 / steps as f32;
            c + egui::vec2(a.cos(), a.sin()) * r
        })
        .collect();
    painter.add(egui::Shape::line(points, stroke));
}

/// Desktop: a row of skill slots at the bottom left, with their keys and
/// cooldowns.
fn skill_bar(ctx: &egui::Context, p: &Platform, window: &Window) {
    let Some(bar) = p.sim.as_ref().and_then(|s| s.skills) else {
        return;
    };
    if bar.count == 0 {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("skills"),
    ));
    let scale = (window.height() / 900.0).clamp(0.8, 1.6);
    let size = 62.0 * scale;
    let gap = 10.0 * scale;
    let margin = 18.0;
    let top = window.height() - margin - size;
    for (i, s) in bar.skills[..bar.count as usize].iter().enumerate() {
        let min = egui::pos2(margin + i as f32 * (size + gap), top);
        let rect = egui::Rect::from_min_size(min, egui::vec2(size, size));
        let color = c32(s.color);
        let ready = readiness(s);
        let rounding = 12.0 * scale;
        painter.rect_filled(
            rect,
            rounding,
            Color32::from_rgba_unmultiplied(15, 17, 23, 200),
        );
        if s.active > 0 {
            painter.rect_filled(rect, rounding, color.gamma_multiply(0.3));
        }
        if ready < 1.0 {
            // The part still cooling down, shrinking from the top.
            let cool = egui::Rect::from_min_max(
                rect.min,
                egui::pos2(rect.max.x, rect.min.y + rect.height() * (1.0 - ready)),
            );
            painter.rect_filled(
                cool,
                rounding,
                Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            );
        }
        let border = if ready >= 1.0 {
            Stroke::new(2.5, color)
        } else {
            Stroke::new(1.5, color.gamma_multiply(0.4))
        };
        painter.rect_stroke(rect, rounding, border, egui::StrokeKind::Inside);
        let slot = mehfil_abi::buttons::SKILLS
            .iter()
            .position(|&b| b == s.button)
            .unwrap_or(i);
        let key = if p.pad_seen {
            crate::input::SKILL_PAD_LABELS
                .get(slot)
                .copied()
                .unwrap_or("")
        } else {
            crate::input::SKILL_KEYS
                .get(slot)
                .map(|k| k.1)
                .unwrap_or("")
        };
        painter.text(
            rect.min + egui::vec2(7.0, 5.0) * scale,
            Align2::LEFT_TOP,
            key,
            bold(12.0 * scale),
            MUTED,
        );
        if s.cooldown > 0 {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                seconds_left(s),
                bold(20.0 * scale),
                Color32::WHITE,
            );
        }
        painter.text(
            egui::pos2(rect.center().x, rect.max.y - 6.0 * scale),
            Align2::CENTER_BOTTOM,
            s.name(),
            FontId::proportional(11.0 * scale),
            if ready >= 1.0 {
                Color32::from_gray(230)
            } else {
                MUTED
            },
        );
    }
}

fn net_window(ctx: &egui::Context, p: &mut Platform) {
    let mut policy = p.policy;
    let mut open = p.show_net;
    // Top right, clear of the touch buttons at the top left, with its own
    // close button so it can always be dismissed.
    egui::Window::new("Network")
        .open(&mut open)
        .anchor(Align2::RIGHT_TOP, [-16.0, 56.0])
        .default_width(520.0)
        .max_height(ctx.content_rect().height() - 80.0)
        .collapsible(false)
        .resizable(false)
        .vscroll(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Send over:");
                for pol in [Policy::All, Policy::Adaptive, Policy::Best] {
                    ui.selectable_value(&mut policy, pol, pol.label());
                }
            });
            let Some(mesh) = &p.mesh else {
                ui.label(RichText::new("Networking is off for this game.").color(MUTED));
                return;
            };
            let mesh = mesh.view();
            ui.label(RichText::new(format!("This device: {} [{}]", mesh.name, mesh.me)).small().color(MUTED));
            for (i, l) in mesh.links().iter().enumerate() {
                ui.label(RichText::new(format!("link {i}: {} → {}", mesh.link_label(i), l.local_addr())).small().monospace());
            }
            ui.separator();
            let mut peers: Vec<_> = mesh.peers().collect();
            peers.sort_by_key(|p| p.id);
            if peers.is_empty() {
                ui.label(RichText::new("No one nearby yet.").color(MUTED));
            }
            for peer in peers {
                ui.label(RichText::new(format!("{}  [{}]   duplicates dropped: {}", peer.name, peer.id, peer.duplicates)).strong());
                let total_first: u64 = peer.paths.iter().map(|p| p.first).sum::<u64>().max(1);
                let best = peer.best_path();
                egui::Grid::new(("paths", peer.id.0)).striped(true).show(ui, |ui| {
                    for h in ["path", "rtt", "jitter", "loss", "arrived first", "tx/rx"] {
                        ui.label(RichText::new(h).small().color(MUTED));
                    }
                    ui.end_row();
                    for (i, path) in peer.paths.iter().enumerate() {
                        let live = path.alive();
                        let name = format!(
                            "{}{} {}",
                            if best == Some(i) { "» " } else { "" },
                            mesh.links()[path.link].name,
                            path.addr
                        );
                        let col = if live { Color32::WHITE } else { MUTED };
                        ui.label(RichText::new(name).monospace().color(col));
                        ui.label(RichText::new(path.rtt_ms.map(|r| format!("{r:.2} ms")).unwrap_or("–".into())).monospace());
                        ui.label(RichText::new(format!("{:.2} ms", path.jitter_ms)).monospace());
                        ui.label(RichText::new(format!("{:.0}%", path.loss() * 100.0)).monospace());
                        ui.label(RichText::new(format!("{:.0}%", path.first as f64 * 100.0 / total_first as f64)).monospace());
                        ui.label(RichText::new(format!("{}/{}", path.tx, path.rx)).monospace().small());
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
            }
            if let Some(sim) = &p.sim {
                ui.separator();
                let s = &sim.stats;
                ui.label(
                    RichText::new(format!(
                        "frame {}   step {:.2} ms   worst tick {:.2} ms   rollbacks {}   re-simulated {}   desyncs {}",
                        s.frame, s.last_step_ms, s.worst_tick_ms, s.rollbacks, s.resimulated, s.desyncs
                    ))
                    .monospace()
                    .small(),
                );
                for (name, ping, behind) in sim.remote_stats() {
                    ui.label(RichText::new(format!("{name}: rollback ping {ping} ms, {behind} frames behind")).monospace().small());
                }
            }
        });
    if policy != p.policy {
        p.set_policy(policy);
    }
    p.show_net = open;
}
