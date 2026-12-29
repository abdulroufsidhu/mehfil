//! The platform's own screens: library, lobby, in-game overlay, network stats.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};
use egui::{Align2, Color32, FontId, RichText, Stroke};
use mehfil_abi::anchor;
use mehfil_net::mesh::Policy;

use crate::render::{OUTLINE_ENEMY, OUTLINE_SELF, OUTLINE_TEAM};
use crate::{Platform, Screen};

const ACCENT: Color32 = Color32::from_rgb(0x4f, 0x9d, 0xff);
const MUTED: Color32 = Color32::from_rgb(0x94, 0xa3, 0xb8);
const PANEL: Color32 = Color32::from_rgb(0x17, 0x1a, 0x23);
const CARD: Color32 = Color32::from_rgb(0x20, 0x24, 0x30);

fn c32(c: u32) -> Color32 {
    Color32::from_rgba_unmultiplied((c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub fn setup_style() {}

fn apply_style(ctx: &egui::Context) {
    // A tap is a press and a release. On a slow frame (a weak phone, a big
    // horde spawning) the release can arrive well after egui's default 0.8 s
    // limit and the tap would be lost. Nothing here uses long-press.
    ctx.options_mut(|o| o.input_options.max_click_duration = 3.0);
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
    match p.screen {
        Screen::Library => library(ctx, p),
        Screen::Lobby => lobby(ctx, p),
        Screen::Playing => {
            if let Ok(w) = windows.single() {
                hud(ctx, p, w);
                if p.touch_seen {
                    touch_overlay(ctx, w, &touches);
                    touch_buttons(ctx, p);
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

fn header(ui: &mut egui::Ui, subtitle: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Mehfil")
                .size(30.0)
                .strong()
                .color(Color32::WHITE),
        );
        ui.add_space(6.0);
        ui.label(RichText::new(subtitle).color(MUTED));
    });
    ui.add_space(6.0);
    ui.separator();
}

fn root_ui(ctx: &egui::Context, id: &'static str) -> egui::Ui {
    egui::Ui::new(
        ctx.clone(),
        egui::Id::new(id),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    )
}

fn library(ctx: &egui::Context, p: &mut Platform) {
    let mut root = root_ui(ctx, "library");
    egui::Panel::bottom("status").show(&mut root, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("You").color(MUTED));
            let mut name = p.name.clone();
            if ui
                .add(egui::TextEdit::singleline(&mut name).desired_width(140.0))
                .changed()
            {
                p.rename(name);
            }
            ui.separator();
            match (&p.mesh, &p.mesh_error) {
                (Some(m), _) => {
                    let m = m.view();
                    let links: Vec<String> = m
                        .links()
                        .iter()
                        .map(|l| format!("{} {}", l.name, l.ip))
                        .collect();
                    ui.label(RichText::new("Networking on").color(OUTLINE_TEAM_C));
                    ui.label(RichText::new(links.join("  ·  ")).color(MUTED).small());
                }
                (None, Some(e)) => {
                    ui.label(
                        RichText::new(format!("Networking unavailable: {e}"))
                            .color(c32(OUTLINE_ENEMY)),
                    );
                }
                (None, None) => {
                    ui.label(
                        RichText::new("Networking off: this game did not ask for it").color(MUTED),
                    );
                }
            }
        });
        ui.add_space(2.0);
    });

    egui::Panel::left("games")
        .resizable(false)
        .exact_size(260.0)
        .show(&mut root, |ui| {
            header(ui, "");
            ui.label(RichText::new("GAMES").small().color(MUTED));
            ui.add_space(4.0);
            if p.exts.is_empty() {
                ui.label("No games installed.");
                ui.label(
                    RichText::new("Run `cargo xtask dist` to package the built-in games.")
                        .color(MUTED)
                        .small(),
                );
            }
            let mut clicked = None;
            for (i, ext) in p.exts.iter().enumerate() {
                let selected = i == p.selected;
                let frame = egui::Frame::new()
                    .fill(if selected { CARD } else { Color32::TRANSPARENT })
                    .stroke(if selected {
                        Stroke::new(1.0, ACCENT)
                    } else {
                        Stroke::NONE
                    })
                    .corner_radius(8.0)
                    .inner_margin(10.0);
                let r = frame
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&ext.manifest.game.name).size(17.0).strong());
                        let players = match ext.multiplayer() {
                            Some(m) => format!("{}–{} players", m.min_players, m.max_players),
                            None => "Single player".into(),
                        };
                        ui.label(
                            RichText::new(format!("v{} · {players}", ext.manifest.game.version))
                                .small()
                                .color(MUTED),
                        );
                    })
                    .response
                    .interact(egui::Sense::click());
                if r.clicked() {
                    clicked = Some(i);
                }
            }
            if let Some(i) = clicked {
                p.select(i);
            }
            for e in &p.ext_errors {
                ui.label(RichText::new(e).small().color(c32(OUTLINE_ENEMY)));
            }
        });

    egui::CentralPanel::default().show(&mut root, |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let Some(ext) = p.ext().cloned() else { return };
                ui.add_space(20.0);
                ui.label(
                    RichText::new(&ext.manifest.game.name)
                        .size(34.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.label(RichText::new(&ext.manifest.game.description).color(MUTED));
                ui.add_space(14.0);

                ui.horizontal(|ui| {
                    chip(ui, OUTLINE_SELF, "You");
                    chip(ui, OUTLINE_TEAM, "Teammates");
                    chip(ui, OUTLINE_ENEMY, "Enemies");
                });
                ui.add_space(14.0);

                mode_picker(ui, p, &ext);

                ui.add_space(18.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("▶  Play solo").size(17.0))
                                .fill(ACCENT.linear_multiply(0.7)),
                        )
                        .clicked()
                    {
                        p.play_solo();
                    }
                    if ext.multiplayer().is_some()
                        && p.mesh.is_some()
                        && ui.button(RichText::new("Host a game").size(17.0)).clicked()
                    {
                        p.host();
                    }
                });

                if ext.multiplayer().is_some() && p.mesh.is_some() {
                    ui.add_space(22.0);
                    ui.label(RichText::new("NEARBY GAMES").small().color(MUTED));
                    ui.add_space(4.0);
                    let found = p.browse();
                    if found.is_empty() {
                        ui.label(
                            RichText::new("Looking for games on every network this device is on…")
                                .color(MUTED),
                        );
                    }
                    for f in found {
                        egui::Frame::new()
                            .fill(CARD)
                            .corner_radius(8.0)
                            .inner_margin(10.0)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().min(560.0));
                                ui.horizontal(|ui| {
                                    let mode = ext
                                        .mode(f.advert.mode)
                                        .map(|m| m.name.clone())
                                        .unwrap_or_default();
                                    ui.label(
                                        RichText::new(format!("{}'s game", f.host_name)).strong(),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "{mode} · {}/{} players · {}",
                                            f.advert.players,
                                            f.advert.max_players,
                                            f.rtt_ms
                                                .map(|r| format!("{r:.1} ms"))
                                                .unwrap_or("…".into())
                                        ))
                                        .color(MUTED),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.button("Join").clicked() {
                                                p.join(&f);
                                            }
                                        },
                                    );
                                });
                            });
                    }
                }

                ui.add_space(24.0);
                let help = if p.touch_seen {
                    "Left side of the screen moves · right side aims and fires · DASH to dash"
                } else {
                    "WASD move · mouse or arrow keys aim and fire · Space dash · F3 network · Esc leave"
                };
                ui.label(RichText::new(help).small().color(MUTED));
            });
    });
}

const OUTLINE_TEAM_C: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x84);

fn chip(ui: &mut egui::Ui, color: u32, label: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
    ui.painter()
        .circle(rect.center(), 7.0, CARD, Stroke::new(3.0, c32(color)));
    ui.label(RichText::new(label).color(MUTED));
    ui.add_space(8.0);
}

fn mode_picker(ui: &mut egui::Ui, p: &mut Platform, ext: &crate::extension::Extension) {
    if ext.manifest.modes.is_empty() {
        return;
    }
    ui.label(RichText::new("MODE").small().color(MUTED));
    let mut new_mode = None;
    ui.horizontal_wrapped(|ui| {
        for m in &ext.manifest.modes {
            if ui.selectable_label(p.mode == m.id, &m.name).clicked() {
                new_mode = Some(m.id);
            }
        }
    });
    if let Some(m) = new_mode {
        p.set_mode(m);
    }
    if let Some(m) = ext.mode(p.mode) {
        if !m.description.is_empty() {
            ui.label(RichText::new(&m.description).color(MUTED));
        }
        if let Some(pn) = &m.param_name {
            ui.horizontal(|ui| {
                ui.label(pn);
                for &c in &m.param_choices {
                    if ui.selectable_label(p.param == c, c.to_string()).clicked() {
                        p.param = c;
                    }
                }
            });
        }
    }
}

fn lobby(ctx: &egui::Context, p: &mut Platform) {
    let ext = p.ext().cloned();
    let mut root = root_ui(ctx, "lobby");
    egui::CentralPanel::default().show(&mut root, |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                header(ui, "Lobby");
                let Some(ext) = ext else { return };
                let me = p.mesh.as_ref().map(|m| m.me);
                let is_host = p.lobby.as_ref().is_some_and(|l| l.is_host());
                let roster = p.lobby.as_ref().and_then(|l| l.roster()).cloned();
                ui.add_space(10.0);
                ui.label(
                    RichText::new(&ext.manifest.game.name)
                        .size(28.0)
                        .strong()
                        .color(Color32::WHITE),
                );

                match &roster {
                    None => {
                        ui.label(RichText::new("Asking the host to let you in…").color(MUTED));
                    }
                    Some(r) => {
                        let mode = ext.mode(r.mode).map(|m| m.name.clone()).unwrap_or_default();
                        ui.label(
                            RichText::new(format!("{mode} · {} players", r.members.len()))
                                .color(MUTED),
                        );
                        ui.add_space(10.0);
                        let my_team = r
                            .members
                            .iter()
                            .find(|m| Some(m.peer) == me)
                            .map(|m| m.team);
                        let team_mode = r.mode == 1;
                        for (i, m) in r.members.iter().enumerate() {
                            let color = if Some(m.peer) == me {
                                OUTLINE_SELF
                            } else if !team_mode || Some(m.team) == my_team {
                                OUTLINE_TEAM
                            } else {
                                OUTLINE_ENEMY
                            };
                            let rtt = p.mesh.as_ref().and_then(|mesh| {
                                mesh.view().peer(m.peer).and_then(|pe| pe.rtt_ms())
                            });
                            egui::Frame::new()
                                .fill(CARD)
                                .corner_radius(8.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.set_width(420.0);
                                    ui.horizontal(|ui| {
                                        chip(ui, color, "");
                                        ui.label(RichText::new(&m.name).strong());
                                        if i == 0 {
                                            ui.label(RichText::new("host").small().color(ACCENT));
                                        }
                                        if team_mode {
                                            ui.label(
                                                RichText::new(format!("team {}", m.team + 1))
                                                    .small()
                                                    .color(MUTED),
                                            );
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let t = if Some(m.peer) == me {
                                                    "you".to_owned()
                                                } else {
                                                    rtt.map(|r| format!("{r:.1} ms"))
                                                        .unwrap_or("…".into())
                                                };
                                                ui.label(RichText::new(t).color(MUTED));
                                            },
                                        );
                                    });
                                });
                        }
                    }
                }

                ui.add_space(16.0);
                if is_host {
                    let before = (p.mode, p.param);
                    mode_picker(ui, p, &ext);
                    if (p.mode, p.param) != before {
                        let (mode, param) = (p.mode, p.param);
                        if let Some(l) = &mut p.lobby {
                            l.configure(mode, param);
                        }
                    }
                    ui.add_space(12.0);
                }
                ui.horizontal(|ui| {
                    if is_host {
                        let min = ext.multiplayer().map(|m| m.min_players).unwrap_or(1) as usize;
                        let ready = roster.as_ref().is_some_and(|r| r.members.len() >= min);
                        if ui
                            .add_enabled(
                                ready,
                                egui::Button::new(RichText::new("▶  Start").size(17.0))
                                    .fill(ACCENT.linear_multiply(0.7)),
                            )
                            .clicked()
                        {
                            if let Some(l) = &mut p.lobby {
                                l.start();
                            }
                        }
                    } else if roster.is_some() {
                        ui.label(RichText::new("Waiting for the host to start…").color(MUTED));
                    }
                    if ui.button("Leave").clicked() {
                        p.leave();
                    }
                });
            });
    });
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
            _ => (egui::pos2(w_px / 2.0, h_px / 2.0), Align2::CENTER_CENTER),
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

/// The virtual sticks and dash button.
fn touch_overlay(ctx: &egui::Context, window: &Window, touches: &Touches) {
    use crate::input::{DASH_RADIUS, STICK_RADIUS, TouchRole, dash_button, touch_roles};
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("touch"),
    ));
    let ring = Color32::from_rgba_unmultiplied(255, 255, 255, 50);
    let knob = Color32::from_rgba_unmultiplied(255, 255, 255, 90);
    let roles = touch_roles(touches, window);
    let dash_down = roles.iter().any(|r| matches!(r, TouchRole::Dash));
    let d = dash_button(window);
    painter.circle(
        egui::pos2(d.x, d.y),
        DASH_RADIUS,
        if dash_down {
            knob
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 25)
        },
        Stroke::new(2.0, ring),
    );
    painter.text(
        egui::pos2(d.x, d.y),
        Align2::CENTER_CENTER,
        "DASH",
        FontId::proportional(15.0),
        knob,
    );
    for role in roles {
        let (origin, at, color) = match role {
            TouchRole::Move { origin, at } => (origin, at, c32(OUTLINE_SELF)),
            TouchRole::Aim { origin, at } => (origin, at, c32(OUTLINE_ENEMY)),
            TouchRole::Dash => continue,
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
                            if best == Some(i) { "★ " } else { "" },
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
