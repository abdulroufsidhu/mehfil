//! The launcher: library, game page, lobby, settings and store screens.
//!
//! Built for the couch as much as the desk: big targets for touch, and every
//! control reachable with a gamepad's D-pad or the arrow keys (see [`Focus`]).
//! Sizes scale with the window height, so a 1280×800 window looks like the
//! design and a phone in landscape gets the same layout, smaller, scrolling.

use bevy_egui::egui;
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};
use mehfil_net::link::LinkKind;
use mehfil_net::mesh::Policy;

use crate::extension::Extension;
use crate::{Platform, Screen};

// Palette.
pub const BG: Color32 = Color32::from_rgb(0x12, 0x14, 0x1b);
const SURFACE: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x27);
const SURFACE_HI: Color32 = Color32::from_rgb(0x23, 0x27, 0x33);
const BUTTON: Color32 = Color32::from_rgb(0x1f, 0x23, 0x2e);
const LINE: Color32 = Color32::from_rgb(0x22, 0x26, 0x32);
const BORDER: Color32 = Color32::from_rgb(0x34, 0x3a, 0x4a);
const ART_WALL: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x3d);
const TEXT: Color32 = Color32::from_rgb(0xe8, 0xea, 0xf0);
const TEXT_2: Color32 = Color32::from_rgb(0xb9, 0xbf, 0xcf);
const MUTED: Color32 = Color32::from_rgb(0x8a, 0x90, 0xa2);
pub const BLUE: Color32 = Color32::from_rgb(0x4f, 0x9d, 0xff);
const BLUE_DARK: Color32 = Color32::from_rgb(0x2b, 0x5a, 0xa0);
const ON_BLUE: Color32 = Color32::from_rgb(0x0b, 0x12, 0x20);
pub const GREEN: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x84);
pub const RED: Color32 = Color32::from_rgb(0xff, 0x4d, 0x5e);
const ZOMBIE: Color32 = Color32::from_rgb(0x7a, 0x3a, 0x42);
const GOLD: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24);
const SELECTED_CARD: Color32 = Color32::from_rgb(0x1d, 0x26, 0x36);

/// The launcher's pages while no game or lobby is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Home,
    Game,
    Store,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// One frame of menu input from keyboard, gamepad and Back buttons.
#[derive(Clone, Copy, Default, Debug)]
pub struct NavInput {
    pub dir: Option<Dir>,
    pub accept: bool,
    pub back: bool,
    pub x: bool,
    pub y: bool,
    /// A gamepad is connected: show its button names in the hints.
    pub gamepad: bool,
}

/// Focus for gamepad and keyboard: spatial navigation over everything that
/// registered itself this frame. Pointer use hides the focus ring; the next
/// D-pad or arrow press brings it back.
#[derive(Default)]
pub struct Focus {
    current: Option<egui::Id>,
    rects: Vec<(egui::Id, Rect, bool)>,
    active: bool,
    moved: bool,
    accept: bool,
}

impl Focus {
    fn begin(&mut self, nav: &NavInput, pointer_used: bool) {
        self.rects.clear();
        if pointer_used {
            self.active = false;
        }
        self.accept = nav.accept;
        if nav.dir.is_some() || nav.accept {
            self.active = true;
        }
    }

    /// Registers a focusable control; true if it was activated (clicked, or
    /// A/Enter while focused).
    fn item(&mut self, ui: &Ui, resp: &Response, primary: bool, s: f32) -> bool {
        let id = resp.id;
        self.rects.push((id, resp.rect, primary));
        let focused = self.active && self.current == Some(id);
        if focused {
            ui.painter().rect_stroke(
                resp.rect.expand(4.0 * s),
                CornerRadius::same((16.0 * s) as u8),
                Stroke::new(3.0 * s, BLUE),
                StrokeKind::Outside,
            );
            if self.moved {
                resp.scroll_to_me(None);
                self.moved = false;
            }
        }
        resp.clicked() || (focused && self.accept)
    }

    fn end(&mut self, dir: Option<Dir>) {
        let current = self
            .current
            .and_then(|id| self.rects.iter().find(|r| r.0 == id).map(|r| r.1));
        if !self.active
            && let Some(primary) = self.rects.iter().find(|r| r.2)
        {
            // Until the user moves the focus, it follows the main action
            // (which may appear a moment later, e.g. once a list loads).
            self.current = Some(primary.0);
            return;
        }
        let Some(from) = current else {
            // Nothing focused (new screen): start on the main action.
            self.current = self
                .rects
                .iter()
                .find(|r| r.2)
                .or(self.rects.first())
                .map(|r| r.0);
            self.moved = true;
            return;
        };
        let Some(dir) = dir else { return };
        let c = from.center();
        let mut best: Option<(f32, egui::Id)> = None;
        for &(id, r, _) in &self.rects {
            if Some(id) == self.current {
                continue;
            }
            let d = r.center() - c;
            // Distance along the direction, and sideways from it.
            let (along, across) = match dir {
                Dir::Up => (-d.y, d.x),
                Dir::Down => (d.y, d.x),
                Dir::Left => (-d.x, d.y),
                Dir::Right => (d.x, d.y),
            };
            if along <= 1.0 {
                continue;
            }
            let score = along + across.abs() * 2.0;
            if best.is_none_or(|b| score < b.0) {
                best = Some((score, id));
            }
        }
        if let Some((_, id)) = best {
            self.current = Some(id);
            self.moved = true;
        }
    }

    /// Forget the focused control, e.g. when the screen changes.
    pub fn reset(&mut self) {
        self.current = None;
    }
}

/// True once [`install_fonts`] has taken effect (the frame after it ran).
pub fn fonts_ready(ctx: &egui::Context) -> bool {
    ctx.fonts(|f| {
        f.definitions()
            .families
            .contains_key(&FontFamily::Name("bold".into()))
    })
}

/// Fonts: Inter only (egui's own fonts are left out to keep the app small),
/// for proportional and monospace text alike.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    fonts.font_data.insert(
        "inter".into(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/Inter-Regular.otf")).into(),
    );
    fonts.font_data.insert(
        "inter-semibold".into(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.otf")).into(),
    );
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".into());
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["inter".to_owned()]);
    let mut bold = vec!["inter-semibold".to_owned()];
    bold.extend(fallback);
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
}

/// 12345 as "12,345".
pub(crate) fn group_digits(v: u32) -> String {
    let digits = v.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// Draws the launcher for the library and lobby screens.
/// Which layout a window gets, by its size in points (dp on Android).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SizeClass {
    /// Desktop windows and tablets: the full design.
    Regular,
    /// Short and wide, like a phone in landscape: everything tighter, so the
    /// home screen still fits without scrolling.
    Compact,
    /// Portrait or thin windows: one column.
    Narrow,
}

impl SizeClass {
    pub fn of(w: f32, h: f32) -> Self {
        if w < 640.0 || w < h * 0.95 {
            Self::Narrow
        } else if h < 600.0 {
            Self::Compact
        } else {
            Self::Regular
        }
    }

    /// The design is drawn at 1280×800; this is how much to scale it.
    fn scale(self, w: f32, h: f32) -> f32 {
        match self {
            Self::Regular => (h / 800.0).min(w / 1100.0).clamp(0.75, 1.5),
            Self::Compact => (h / 560.0).clamp(0.62, 1.0),
            Self::Narrow => (w / 720.0).clamp(0.62, 1.2),
        }
    }

    /// Page padding: (sides, top, bottom).
    fn padding(self, s: f32) -> (f32, f32, f32) {
        match self {
            Self::Regular => (32.0 * s, 28.0 * s, 24.0 * s),
            Self::Compact => (24.0 * s, 16.0 * s, 14.0 * s),
            Self::Narrow => (16.0 * s, 16.0 * s, 16.0 * s),
        }
    }
}

pub fn show(ctx: &egui::Context, p: &mut Platform) {
    let screen = ctx.content_rect();
    let class = SizeClass::of(screen.width(), screen.height());
    let s = class.scale(screen.width(), screen.height());
    let typing = ctx.egui_wants_keyboard_input();
    let mut nav = p.nav;
    if typing {
        // Keys belong to the text field; only Back (Esc) leaves it.
        nav = NavInput {
            back: nav.back,
            gamepad: nav.gamepad,
            ..Default::default()
        };
        if nav.back {
            ctx.memory_mut(|m| m.stop_text_input());
            nav.back = false;
        }
    }
    let pointer_used = ctx.input(|i| i.pointer.delta().length() > 0.5 || i.pointer.any_pressed());
    let mut focus = std::mem::take(&mut p.focus);
    focus.begin(&nav, pointer_used);

    let key = (p.screen, p.page);
    if p.last_view != Some(key) {
        p.last_view = Some(key);
        focus.reset();
    }

    let mut root = Ui::new(
        ctx.clone(),
        egui::Id::new("launcher"),
        UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(screen),
    );
    root.painter().rect_filled(screen, 0.0, BG);

    let top_h = 64.0 * s;
    let show_hints = !(p.touch_seen && !nav.gamepad);
    let hint_h = if show_hints { 56.0 * s } else { 0.0 };
    let top = Rect::from_min_size(screen.min, vec2(screen.width(), top_h));
    let bottom = Rect::from_min_max(pos2(screen.min.x, screen.max.y - hint_h), screen.max);
    let content = Rect::from_min_max(
        pos2(screen.min.x, top.max.y),
        pos2(screen.max.x, bottom.min.y),
    );

    let mut ctx_ = View {
        s,
        focus: &mut focus,
        class,
        touch: p.touch_seen,
    };
    let (pad_x, pad_top, pad_bottom) = class.padding(s);
    let margin = egui::Margin {
        left: pad_x as i8,
        right: pad_x as i8,
        top: pad_top as i8,
        bottom: pad_bottom as i8,
    };
    // Home fits the window exactly (no scrolling) except in one column.
    let fixed = key == (Screen::Library, Page::Home) && class != SizeClass::Narrow;
    root.scope_builder(UiBuilder::new().max_rect(top), |ui| {
        top_bar(ui, p, &mut ctx_)
    });
    root.scope_builder(UiBuilder::new().max_rect(content), |ui| {
        if fixed {
            let inner = Rect::from_min_max(
                content.min + vec2(pad_x, pad_top),
                content.max - vec2(pad_x, pad_bottom),
            );
            ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                home(ui, p, &mut ctx_, Some(inner.height()))
            });
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(("page", key.0 as u8, key.1 as u8))
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(margin)
                    .show(ui, |ui| match p.screen {
                        Screen::Lobby => lobby(ui, p, &mut ctx_),
                        _ => match p.page {
                            Page::Home => home(ui, p, &mut ctx_, None),
                            Page::Game => game_page(ui, p, &mut ctx_),
                            Page::Store => store(ui, p, &mut ctx_),
                            Page::Settings => settings(ui, p, &mut ctx_),
                        },
                    });
            });
    });
    if show_hints {
        root.scope_builder(UiBuilder::new().max_rect(bottom), |ui| hints(ui, p, s));
    }

    // Back, and the X/Y shortcuts, when no control used them.
    if nav.back {
        match (p.screen, p.page) {
            (Screen::Lobby, _) => p.leave(),
            (_, Page::Home) => {}
            _ => p.page = Page::Home,
        }
    }
    if nav.x && p.screen == Screen::Library && p.page != Page::Settings {
        host(p);
    }
    if nav.y {
        match p.screen {
            Screen::Lobby => p.show_net = !p.show_net,
            _ => p.page = Page::Settings,
        }
    }
    focus.end(nav.dir);
    p.focus = focus;
}

struct View<'a> {
    s: f32,
    focus: &'a mut Focus,
    class: SizeClass,
    /// Touch screen: keep every control at least a finger tall.
    touch: bool,
}

/// The smallest control height on touch screens, in points (dp).
const MIN_TOUCH: f32 = 40.0;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Secondary,
    Join,
    Tab { selected: bool },
}

/// A large rounded button. Returns true when activated.
fn button(ui: &mut Ui, v: &mut View, size: Vec2, label: &str, kind: Kind, primary: bool) -> bool {
    let s = v.s;
    let size = if v.touch {
        vec2(size.x, size.y.max(MIN_TOUCH))
    } else {
        size
    };
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let (fill, fg, stroke, font, radius) = match kind {
        Kind::Primary => (
            if hovered {
                Color32::from_rgb(0x6c, 0xae, 0xff)
            } else {
                BLUE
            },
            ON_BLUE,
            Stroke::NONE,
            bold(18.0 * s),
            14.0,
        ),
        Kind::Secondary => (
            if hovered { SURFACE_HI } else { BUTTON },
            TEXT,
            Stroke::new(1.0, BORDER),
            bold(17.0 * s),
            14.0,
        ),
        Kind::Join => (
            if hovered {
                Color32::from_rgb(0x35, 0x6c, 0xbd)
            } else {
                BLUE_DARK
            },
            Color32::WHITE,
            Stroke::NONE,
            bold(15.0 * s),
            10.0,
        ),
        Kind::Tab { selected } => (
            if selected || hovered {
                SURFACE_HI
            } else {
                Color32::TRANSPARENT
            },
            if selected {
                TEXT
            } else {
                Color32::from_rgb(0x9a, 0xa0, 0xb2)
            },
            Stroke::NONE,
            bold(15.0 * s),
            size.y / 2.0 / s,
        ),
    };
    let r = CornerRadius::same((radius * s).min(127.0) as u8);
    ui.painter().rect(rect, r, fill, stroke, StrokeKind::Inside);
    let mut text_x = rect.center().x;
    if kind == Kind::Primary && label.starts_with("Play") {
        // A play triangle before the label.
        let g = ui
            .painter()
            .layout_no_wrap(label.to_owned(), font.clone(), fg);
        let tri = 14.0 * s;
        let start = rect.center().x - (g.size().x + tri + 10.0 * s) / 2.0;
        let cy = rect.center().y;
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                pos2(start, cy - tri * 0.55),
                pos2(start + tri, cy),
                pos2(start, cy + tri * 0.55),
            ],
            fg,
            Stroke::NONE,
        ));
        text_x = start + tri + 10.0 * s + g.size().x / 2.0;
    }
    ui.painter().text(
        pos2(text_x, rect.center().y),
        Align2::CENTER_CENTER,
        label,
        font,
        fg,
    );
    v.focus.item(ui, &resp, primary, s)
}

fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, TEXT)
        .size()
        .x
}

fn section_label(ui: &mut Ui, s: f32, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(bold(13.0 * s))
            .color(MUTED)
            .extra_letter_spacing(1.2 * s),
    );
}

fn rings(painter: &egui::Painter, c: Pos2, r: f32, width: f32) {
    painter.circle_stroke(c + vec2(-r * 0.65, -r * 0.45), r, Stroke::new(width, BLUE));
    painter.circle_stroke(c + vec2(r * 0.65, -r * 0.45), r, Stroke::new(width, GREEN));
    painter.circle_stroke(c + vec2(0.0, r * 0.65), r, Stroke::new(width, RED));
}

// ---------------------------------------------------------------- top bar

fn top_bar(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    let rect = ui.max_rect();
    ui.painter()
        .hline(rect.x_range(), rect.max.y - 0.5, Stroke::new(1.0, LINE));
    let pad = 32.0 * s;
    let inner = rect.shrink2(vec2(pad, 0.0));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0 * s;
            let (logo, _) = ui.allocate_exact_size(vec2(30.0 * s, 30.0 * s), Sense::hover());
            rings(ui.painter(), logo.center(), 6.5 * s, 2.4 * s);
            // One column: the tabs need the room; logo, icons and avatar only.
            let slim = v.class == SizeClass::Narrow;
            if !slim {
                ui.add_space(4.0 * s);
                ui.label(
                    egui::RichText::new("Mehfil")
                        .font(bold(22.0 * s))
                        .color(TEXT),
                );
            }
            ui.add_space(if slim { 4.0 } else { 24.0 } * s);
            let in_library = p.screen == Screen::Library;
            for (label, page) in [
                ("Library", Page::Home),
                ("Get games", Page::Store),
                ("Settings", Page::Settings),
            ] {
                let selected =
                    in_library && (p.page == page || (page == Page::Home && p.page == Page::Game));
                let w = text_width(ui, label, bold(15.0 * s)) + 32.0 * s;
                if button(
                    ui,
                    v,
                    vec2(w, 40.0 * s),
                    label,
                    Kind::Tab { selected },
                    false,
                ) {
                    if p.screen == Screen::Lobby {
                        p.leave();
                    }
                    p.page = page;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0 * s;
                // Profile chip: opens settings.
                let name = p.name.clone();
                let w = if slim {
                    40.0 * s
                } else {
                    text_width(ui, &name, bold(15.0 * s)) + 58.0 * s
                };
                let (r, resp) = ui.allocate_exact_size(vec2(w, 40.0 * s), Sense::click());
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same((20.0 * s) as u8),
                    if resp.hovered() { SURFACE_HI } else { SURFACE },
                );
                let av = pos2(r.min.x + 20.0 * s, r.center().y);
                ui.painter()
                    .circle(av, 12.5 * s, SURFACE_HI, Stroke::new(3.0 * s, BLUE));
                let initial: String = name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().collect())
                    .unwrap_or_default();
                ui.painter()
                    .text(av, Align2::CENTER_CENTER, initial, bold(13.0 * s), TEXT);
                if !slim {
                    ui.painter().text(
                        pos2(av.x + 20.0 * s, r.center().y),
                        Align2::LEFT_CENTER,
                        &name,
                        bold(15.0 * s),
                        TEXT,
                    );
                }
                if v.focus.item(ui, &resp, false, s) {
                    if p.screen == Screen::Lobby {
                        p.leave();
                    }
                    p.page = Page::Settings;
                }

                // Connection chip.
                let (label, ok) = connection_label(p);
                let w = if slim {
                    40.0 * s
                } else {
                    text_width(ui, &label, regular(14.0 * s)) + 46.0 * s
                };
                let (r, chip) = ui.allocate_exact_size(vec2(w, 36.0 * s), Sense::hover());
                if slim {
                    chip.on_hover_text(&label);
                }
                ui.painter()
                    .rect_filled(r, CornerRadius::same((18.0 * s) as u8), SURFACE);
                let icon = pos2(r.min.x + 20.0 * s, r.center().y + 3.0 * s);
                let col = if ok { GREEN } else { MUTED };
                for (i, rad) in [4.0, 8.0, 12.0].into_iter().enumerate() {
                    if i == 0 {
                        ui.painter().circle_filled(icon, 1.8 * s, col);
                    } else {
                        arc(ui.painter(), icon, rad * s, Stroke::new(2.0 * s, col));
                    }
                }
                if !slim {
                    ui.painter().text(
                        pos2(r.min.x + 34.0 * s, r.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        regular(14.0 * s),
                        TEXT_2,
                    );
                }
            });
        },
    );
}

/// An upward arc (Wi-Fi symbol segment).
fn arc(painter: &egui::Painter, c: Pos2, r: f32, stroke: Stroke) {
    let pts: Vec<Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (1.25 + 0.5 * i as f32 / 12.0);
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    painter.add(egui::Shape::line(pts, stroke));
}

/// "Wi-Fi", "Wi-Fi · Ethernet", "This device only", "Offline"…
fn connection_label(p: &Platform) -> (String, bool) {
    if cfg!(target_arch = "wasm32") {
        return ("Solo in the browser".into(), false);
    }
    let Some(mesh) = &p.mesh else {
        return match &p.mesh_error {
            Some(_) if cfg!(target_arch = "wasm32") => ("Solo in the browser".into(), false),
            Some(_) => ("Offline".into(), false),
            None => ("Networking off".into(), false),
        };
    };
    let view = mesh.view();
    let mut kinds: Vec<&str> = Vec::new();
    for l in view.links() {
        let k = link_kind(&l.name, l.kind);
        if k != "This device" && !kinds.contains(&k) {
            kinds.push(k);
        }
    }
    if kinds.is_empty() {
        ("This device only".into(), false)
    } else {
        (kinds.join(" · "), true)
    }
}

/// A friendly name for a network link.
fn link_kind(iface: &str, kind: LinkKind) -> &'static str {
    match kind {
        LinkKind::Loopback => "This device",
        LinkKind::Ble => "Bluetooth",
        LinkKind::WifiDirect => "Wi-Fi Direct",
        LinkKind::Lan => {
            let n = iface.to_ascii_lowercase();
            if n.starts_with("wl")
                || n.contains("wi-fi")
                || n.contains("wifi")
                || n.starts_with("ap")
            {
                "Wi-Fi"
            } else if n.starts_with("en") || n.starts_with("eth") {
                "Ethernet"
            } else if n.starts_with("rndis") || n.starts_with("usb") || n.starts_with("rmnet") {
                "USB / mobile"
            } else {
                "Network"
            }
        }
    }
}

// ---------------------------------------------------------------- home

fn host(p: &mut Platform) {
    let can = p.ext().is_some_and(|e| e.multiplayer().is_some()) && p.mesh.is_some();
    if can {
        p.host();
    }
}

fn players_label(ext: &Extension) -> String {
    match ext.multiplayer() {
        Some(m) if m.min_players == m.max_players => format!("{} players", m.max_players),
        Some(m) => format!("{}–{} players", m.min_players, m.max_players),
        None => "Single player".into(),
    }
}

/// Height of the "YOUR GAMES" block: label, spacing and one row of tiles.
fn games_block_height(s: f32) -> f32 {
    13.0 * s * 1.5 + 12.0 * s + TILE.y * s
}

/// A game tile in the library row, before scaling.
const TILE: Vec2 = vec2(220.0, 124.0);

/// The home screen. With `fit_height` the layout fills exactly that height
/// (side by side, nothing to scroll); without it, one scrolling column.
fn home(ui: &mut Ui, p: &mut Platform, v: &mut View, fit_height: Option<f32>) {
    let s = v.s;
    let gap = if v.class == SizeClass::Compact {
        16.0 * s
    } else {
        24.0 * s
    };
    let avail_w = ui.available_width();
    let screen_h = ui.ctx().content_rect().height();
    let has_games = !p.exts.is_empty();

    match fit_height {
        Some(h) => {
            let side = if has_games {
                (340.0 * s).min(avail_w * 0.34)
            } else {
                0.0
            };
            let left_w = if has_games {
                avail_w - side - gap
            } else {
                avail_w
            };
            // The games row first; the hero gets whatever height is left.
            let hero_h = (h - games_block_height(s) - gap).clamp(110.0, 440.0 * s);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    ui.spacing_mut().item_spacing.y = gap;
                    hero_or_empty(ui, p, v, left_w, hero_h);
                    library_row(ui, p, v);
                });
                if has_games {
                    ui.vertical(|ui| {
                        ui.set_width(side);
                        // A long list scrolls in its own column, not the page.
                        egui::ScrollArea::vertical()
                            .id_salt("nearby")
                            .max_height(h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| nearby(ui, p, v));
                    });
                }
            });
        }
        None => {
            // One column: the hero takes at most half the screen, so the
            // games row is always in view.
            let hero_h = (screen_h * 0.5).clamp(170.0, 380.0 * s);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = gap;
                hero_or_empty(ui, p, v, avail_w, hero_h);
                library_row(ui, p, v);
                nearby(ui, p, v);
            });
        }
    }
}

fn hero_or_empty(ui: &mut Ui, p: &mut Platform, v: &mut View, width: f32, height: f32) {
    if let Some(ext) = p.ext().cloned() {
        hero(ui, p, v, &ext, width, height);
    } else {
        empty_library(ui, p, v, width, height);
    }
}

/// A text block cut to `rows` lines, ending in "…" if it was longer.
fn clamped_text(ui: &mut Ui, text: &str, font: FontId, color: Color32, rows: usize) {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, ui.available_width());
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = false;
    job.wrap.overflow_character = Some('…');
    ui.add(egui::Label::new(job));
}

/// The panel at the top of home: art behind, text and buttons at the
/// bottom left. What it shows adapts to its height: the tags go first, then
/// the description, and the title shrinks, so it never overflows.
struct Hero<'a> {
    title: &'a str,
    text: &'a str,
    tags: Vec<String>,
    primary: &'a str,
    secondary: Option<&'a str>,
}

/// Draws a hero panel; returns which button was pressed (0 or 1).
fn hero_panel(
    ui: &mut Ui,
    v: &mut View,
    width: f32,
    height: f32,
    h: Hero,
    art: impl FnOnce(&egui::Painter, Rect),
) -> Option<u8> {
    let s = v.s;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    let bg = Color32::from_rgb(0x19, 0x1c, 0x25);
    painter.rect_filled(rect, CornerRadius::same((20.0 * s) as u8), bg);
    art(&painter, rect);
    fade_left(&painter, rect, bg);

    let pad = (40.0 * s).min(height * 0.11).max(12.0);
    let inner = Rect::from_min_max(
        rect.min + vec2(pad * 1.2, pad),
        pos2(
            (rect.min.x + pad * 1.2 + 440.0 * s).min(rect.max.x - pad),
            rect.max.y - pad,
        ),
    );
    let room = inner.height();
    let button_h = if v.touch {
        (56.0 * s).max(MIN_TOUCH)
    } else {
        56.0 * s
    };
    let gap = (14.0 * s).min(room * 0.06);
    let title_size = (room * 0.22).clamp(20.0, 56.0 * s);
    let text_size = (17.0 * s).max(12.0);
    // Drop what doesn't fit, least important first.
    let used = button_h + gap + title_size * 1.25;
    let text_h = text_size * 1.35 * 2.0 + gap;
    let tags_h = 26.0 * s + gap;
    let show_text = used + text_h <= room;
    let show_tags = show_text && used + text_h + tags_h <= room;

    let mut pressed = None;
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::bottom_up(Align::Min)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing = vec2(12.0 * s, gap);
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(w, button_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 12.0 * s;
            let pw = (text_width(ui, h.primary, bold(18.0 * s)) + 72.0 * s).max(120.0 * s);
            if button(ui, v, vec2(pw, button_h), h.primary, Kind::Primary, true) {
                pressed = Some(0);
            }
            if let Some(label) = h.secondary {
                let sw = text_width(ui, label, bold(17.0 * s)) + 48.0 * s;
                if button(ui, v, vec2(sw, button_h), label, Kind::Secondary, false) {
                    pressed = Some(1);
                }
            }
        },
    );
    if show_text {
        ui.add_space(-gap * 0.4);
        ui.allocate_ui_with_layout(
            vec2(w, text_size * 1.35 * 2.0),
            Layout::top_down(Align::Min),
            |ui| clamped_text(ui, h.text, regular(text_size), TEXT_2, 2),
        );
    }
    ui.label(
        egui::RichText::new(h.title)
            .font(bold(title_size))
            .color(TEXT),
    );
    if show_tags && !h.tags.is_empty() {
        ui.allocate_ui_with_layout(
            vec2(w, 26.0 * s),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0 * s;
                for t in &h.tags {
                    tag(ui, s, t);
                }
            },
        );
    }
    pressed
}

fn empty_library(ui: &mut Ui, p: &mut Platform, v: &mut View, width: f32, height: f32) {
    let s = v.s;
    let pressed = hero_panel(
        ui,
        v,
        width,
        height,
        Hero {
            title: "No games yet",
            text: "Mehfil is the place your games live. Pick one to download; it takes a few seconds.",
            tags: Vec::new(),
            primary: "Get games",
            secondary: None,
        },
        |painter, rect| {
            let r = (rect.height() * 0.13).min(46.0 * s);
            rings(
                painter,
                rect.right_center() - vec2(rect.width() * 0.22, 0.0),
                r,
                r * 0.2,
            );
        },
    );
    if pressed == Some(0) {
        p.page = Page::Store;
    }
}

fn hero(ui: &mut Ui, p: &mut Platform, v: &mut View, ext: &Extension, width: f32, height: f32) {
    let multiplayer = ext.multiplayer().is_some();
    let can_host = multiplayer && p.mesh.is_some();
    let mut tags = vec![players_label(ext)];
    if multiplayer {
        tags.push("Local multiplayer".into());
    }
    let pressed = hero_panel(
        ui,
        v,
        width,
        height,
        Hero {
            title: &ext.manifest.game.name,
            text: &ext.manifest.game.description,
            tags,
            primary: "Play",
            secondary: can_host.then_some("Host a game"),
        },
        arena_art,
    );
    match pressed {
        Some(0) => p.page = Page::Game,
        Some(_) => host(p),
        None => {}
    }
}

fn tag(ui: &mut Ui, s: f32, text: &str) {
    egui::Frame::new()
        .fill(SURFACE_HI)
        .corner_radius(CornerRadius::same((6.0 * s) as u8))
        .inner_margin(egui::Margin::symmetric((10.0 * s) as i8, (5.0 * s) as i8))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).font(bold(13.0 * s)).color(TEXT_2));
        });
}

/// The shooter's key art: a top-down arena, drawn rather than shipped as an
/// image, scaled to cover `rect`.
fn arena_art(painter: &egui::Painter, rect: Rect) {
    let k = (rect.width() / 820.0).max(rect.height() / 400.0);
    let off = rect.center() - vec2(410.0, 200.0) * k;
    let at = |x: f32, y: f32| off + vec2(x, y) * k;
    let wall = |x: f32, y: f32, w: f32, h: f32| {
        painter.rect_filled(
            Rect::from_min_size(at(x, y), vec2(w, h) * k),
            4.0 * k,
            ART_WALL,
        );
    };
    wall(470.0, 60.0, 90.0, 90.0);
    wall(640.0, 230.0, 36.0, 150.0);
    wall(380.0, 300.0, 160.0, 28.0);
    painter.line_segment(
        [at(640.0, 189.0), at(720.0, 170.0)],
        Stroke::new(3.0 * k, Color32::from_rgb(0xff, 0xd3, 0x6e)),
    );
    painter.circle(
        at(600.0, 190.0),
        15.0 * k,
        SURFACE_HI,
        Stroke::new(4.0 * k, BLUE),
    );
    painter.rect_filled(
        Rect::from_min_size(at(614.0, 186.0), vec2(18.0, 6.0) * k),
        2.0 * k,
        Color32::from_rgb(0xd7, 0xdb, 0xe6),
    );
    painter.circle(
        at(545.0, 235.0),
        15.0 * k,
        SURFACE_HI,
        Stroke::new(4.0 * k, GREEN),
    );
    for (x, y) in [
        (745.0, 160.0),
        (770.0, 200.0),
        (735.0, 250.0),
        (790.0, 120.0),
        (700.0, 95.0),
        (455.0, 370.0),
    ] {
        painter.circle(at(x, y), 10.0 * k, ZOMBIE, Stroke::new(3.0 * k, RED));
    }
}

/// Fades the left part of `rect` to `color`, so text over art stays legible.
fn fade_left(painter: &egui::Painter, rect: Rect, color: Color32) {
    let solid = rect.min.x + rect.width() * 0.4;
    let clear = rect.min.x + rect.width() * 0.68;
    painter.rect_filled(
        Rect::from_min_max(rect.min, pos2(solid, rect.max.y)),
        CornerRadius {
            nw: 20,
            sw: 20,
            ne: 0,
            se: 0,
        },
        color,
    );
    let mut mesh = egui::Mesh::default();
    let t = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 0);
    mesh.colored_vertex(pos2(solid, rect.min.y), color);
    mesh.colored_vertex(pos2(clear, rect.min.y), t);
    mesh.colored_vertex(pos2(clear, rect.max.y), t);
    mesh.colored_vertex(pos2(solid, rect.max.y), color);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

fn library_row(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 12.0 * s;
        section_label(ui, s, "YOUR GAMES");
        // One row; more games than fit scroll sideways.
        egui::ScrollArea::horizontal()
            .id_salt("games-row")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(16.0 * s, 16.0 * s);
                    let size = TILE * s;
                    let mut pick = None;
                    for (i, ext) in p.exts.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                        let painter = ui.painter_at(rect);
                        let r = CornerRadius::same((14.0 * s) as u8);
                        painter.rect_filled(
                            rect,
                            r,
                            if resp.hovered() { SURFACE_HI } else { SURFACE },
                        );
                        rings(
                            &painter,
                            rect.min + vec2(150.0, 55.0) * s,
                            11.0 * s,
                            3.5 * s,
                        );
                        for (x, y) in [(195.0, 34.0), (200.0, 78.0)] {
                            painter.circle(
                                rect.min + vec2(x, y) * s,
                                7.0 * s,
                                ZOMBIE,
                                Stroke::new(2.5 * s, RED),
                            );
                        }
                        painter.text(
                            rect.left_bottom() + vec2(16.0, -14.0) * s,
                            Align2::LEFT_BOTTOM,
                            &ext.manifest.game.name,
                            bold(17.0 * s),
                            TEXT,
                        );
                        if i == p.selected {
                            painter.rect_stroke(
                                rect,
                                r,
                                Stroke::new(2.0 * s, BORDER),
                                StrokeKind::Inside,
                            );
                        }
                        if v.focus.item(ui, &resp, false, s) {
                            pick = Some(i);
                        }
                    }
                    if let Some(i) = pick {
                        p.select(i);
                        p.page = Page::Game;
                    }
                    // "Get more games" tile.
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    let painter = ui.painter_at(rect);
                    dashed_rect(
                        &painter,
                        rect.shrink(1.0 * s),
                        14.0 * s,
                        Stroke::new(2.0 * s, BORDER),
                        8.0 * s,
                    );
                    let c = rect.center() - vec2(0.0, 12.0 * s);
                    let col = if resp.hovered() {
                        TEXT
                    } else {
                        Color32::from_rgb(0x9a, 0xa0, 0xb2)
                    };
                    painter.line_segment(
                        [c - vec2(11.0 * s, 0.0), c + vec2(11.0 * s, 0.0)],
                        Stroke::new(2.0 * s, col),
                    );
                    painter.line_segment(
                        [c - vec2(0.0, 11.0 * s), c + vec2(0.0, 11.0 * s)],
                        Stroke::new(2.0 * s, col),
                    );
                    painter.text(
                        rect.center() + vec2(0.0, 22.0 * s),
                        Align2::CENTER_CENTER,
                        "Get more games",
                        bold(15.0 * s),
                        col,
                    );
                    if v.focus.item(ui, &resp, false, s) {
                        p.page = Page::Store;
                    }
                })
            });
    });
}

/// A dashed rounded-rectangle outline (approximated with straight dashes on
/// the sides and solid corners).
fn dashed_rect(painter: &egui::Painter, r: Rect, radius: f32, stroke: Stroke, dash: f32) {
    let sides = [
        (
            pos2(r.min.x + radius, r.min.y),
            pos2(r.max.x - radius, r.min.y),
        ),
        (
            pos2(r.max.x, r.min.y + radius),
            pos2(r.max.x, r.max.y - radius),
        ),
        (
            pos2(r.max.x - radius, r.max.y),
            pos2(r.min.x + radius, r.max.y),
        ),
        (
            pos2(r.min.x, r.max.y - radius),
            pos2(r.min.x, r.min.y + radius),
        ),
    ];
    for (a, b) in sides {
        painter.add(egui::Shape::dashed_line(&[a, b], stroke, dash, dash * 0.75));
    }
    for (c, start) in [
        (pos2(r.min.x + radius, r.min.y + radius), 1.0),
        (pos2(r.max.x - radius, r.min.y + radius), 1.5),
        (pos2(r.max.x - radius, r.max.y - radius), 0.0),
        (pos2(r.min.x + radius, r.max.y - radius), 0.5),
    ] {
        let pts: Vec<Pos2> = (0..=6)
            .map(|i| {
                let a = std::f32::consts::PI * (start + 0.5 * i as f32 / 6.0);
                c + vec2(a.cos(), a.sin()) * radius
            })
            .collect();
        painter.add(egui::Shape::line(pts, stroke));
    }
}

fn nearby(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    if p.exts.is_empty() {
        return;
    }
    ui.spacing_mut().item_spacing.y = 12.0 * s;
    section_label(ui, s, "NEARBY GAMES");
    let Some(ext) = p.ext().cloned() else { return };
    if ext.multiplayer().is_none() {
        note(ui, s, "This game is single player.");
        return;
    }
    if p.mesh.is_none() {
        let msg = if cfg!(target_arch = "wasm32") {
            "Playing with others isn't available in the browser yet."
        } else {
            "Networking is off, so nearby games can't be found."
        };
        note(ui, s, msg);
        return;
    }
    let found = p.browse();
    let mut join = None;
    for f in &found {
        egui::Frame::new()
            .fill(SURFACE)
            .corner_radius(CornerRadius::same((14.0 * s) as u8))
            .inner_margin((16.0 * s) as i8)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0 * s;
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(10.0 * s, 10.0 * s), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 5.0 * s, GREEN);
                    ui.label(
                        egui::RichText::new(format!("{}'s game", f.host_name))
                            .font(bold(16.0 * s))
                            .color(TEXT),
                    );
                });
                let mode = ext
                    .mode(f.advert.mode)
                    .map(|m| m.name.clone())
                    .unwrap_or_default();
                ui.label(
                    egui::RichText::new(format!(
                        "{} · {mode} · {} of {} players",
                        ext.manifest.game.name, f.advert.players, f.advert.max_players
                    ))
                    .font(regular(14.0 * s))
                    .color(TEXT_2),
                );
                ui.horizontal(|ui| {
                    let ping = f
                        .rtt_ms
                        .map(|r| format!("{} away", ms(r)))
                        .unwrap_or_else(|| "Measuring…".into());
                    ui.label(
                        egui::RichText::new(ping)
                            .font(regular(13.0 * s))
                            .color(MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, v, vec2(80.0 * s, 40.0 * s), "Join", Kind::Join, false) {
                            join = Some(f.clone());
                        }
                    });
                });
            });
    }
    if let Some(f) = join {
        p.join(&f);
    }
    note(
        ui,
        s,
        if found.is_empty() {
            "Looking for games on every network this device is on. They show up here by themselves."
        } else {
            "Games on your networks show up here by themselves."
        },
    );
}

fn note(ui: &mut Ui, s: f32, text: &str) {
    egui::Frame::new()
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same((14.0 * s) as u8))
        .inner_margin((16.0 * s) as i8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(regular(14.0 * s))
                        .color(MUTED),
                )
                .wrap(),
            );
        });
}

// ---------------------------------------------------------------- game page

fn back_button(ui: &mut Ui, v: &mut View, primary: bool) -> bool {
    let s = v.s;
    let (rect, resp) = ui.allocate_exact_size(vec2(44.0 * s, 44.0 * s), Sense::click());
    ui.painter().circle_filled(
        rect.center(),
        22.0 * s,
        if resp.hovered() { SURFACE_HI } else { SURFACE },
    );
    let c = rect.center();
    let st = Stroke::new(2.4 * s, TEXT);
    ui.painter()
        .line_segment([c + vec2(3.0, -7.0) * s, c + vec2(-4.0, 0.0) * s], st);
    ui.painter()
        .line_segment([c + vec2(-4.0, 0.0) * s, c + vec2(3.0, 7.0) * s], st);
    v.focus.item(ui, &resp, primary, s)
}

fn legend(ui: &mut Ui, s: f32) {
    ui.spacing_mut().item_spacing.x = 6.0 * s;
    for (c, label) in [(BLUE, "You"), (GREEN, "Team"), (RED, "Enemy")] {
        let (r, _) = ui.allocate_exact_size(vec2(14.0 * s, 14.0 * s), Sense::hover());
        ui.painter()
            .circle_stroke(r.center(), 5.5 * s, Stroke::new(3.0 * s, c));
        ui.label(
            egui::RichText::new(label)
                .font(regular(14.0 * s))
                .color(TEXT_2),
        );
        ui.add_space(8.0 * s);
    }
}

fn game_page(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    let Some(ext) = p.ext().cloned() else {
        p.page = Page::Home;
        return;
    };
    ui.spacing_mut().item_spacing.y = 22.0 * s;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0 * s;
        if back_button(ui, v, false) {
            p.page = Page::Home;
        }
        ui.label(
            egui::RichText::new(&ext.manifest.game.name)
                .font(bold(40.0 * s))
                .color(TEXT),
        );
        ui.add_space(16.0 * s);
        legend(ui, s);
    });
    mode_cards(ui, p, v, &ext);
    param_pills(ui, p, v, &ext);
    ui.add_space(10.0 * s);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0 * s;
        let w = text_width(ui, "Play solo", bold(18.0 * s)) + 92.0 * s;
        if button(ui, v, vec2(w, 60.0 * s), "Play solo", Kind::Primary, true) {
            p.play_solo();
        }
        if ext.multiplayer().is_some() && p.mesh.is_some() {
            let label = "Host for friends nearby";
            let w = text_width(ui, label, bold(17.0 * s)) + 56.0 * s;
            if button(ui, v, vec2(w, 60.0 * s), label, Kind::Secondary, false) {
                host(p);
            }
        }
    });
}

fn mode_cards(ui: &mut Ui, p: &mut Platform, v: &mut View, ext: &Extension) {
    let s = v.s;
    if ext.manifest.modes.is_empty() {
        return;
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 14.0 * s;
        section_label(ui, s, "CHOOSE A MODE");
        let n = ext.manifest.modes.len().min(3) as f32;
        let gap = 16.0 * s;
        // Rounded down (and a point spare) so a row of cards never wraps.
        let w = (((ui.available_width() - gap * (n - 1.0)) / n).floor() - 1.0).max(200.0 * s);
        let card_h = if v.class == SizeClass::Compact {
            120.0
        } else {
            150.0
        } * s;
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            for m in &ext.manifest.modes {
                let selected = p.mode == m.id;
                let (rect, resp) = ui.allocate_exact_size(vec2(w, card_h), Sense::click());
                let r = CornerRadius::same((16.0 * s) as u8);
                let fill = if selected {
                    SELECTED_CARD
                } else if resp.hovered() {
                    SURFACE_HI
                } else {
                    SURFACE
                };
                let stroke = if selected {
                    Stroke::new(3.0 * s, BLUE)
                } else {
                    Stroke::new(1.0, ART_WALL)
                };
                ui.painter().rect(rect, r, fill, stroke, StrokeKind::Inside);
                let pad = 22.0 * s;
                ui.painter().text(
                    rect.min + vec2(pad, pad),
                    Align2::LEFT_TOP,
                    &m.name,
                    bold(22.0 * s),
                    TEXT,
                );
                // This device's best, for the setting that would be played.
                let param = if selected { p.param } else { m.param_default };
                let best = m
                    .scores
                    .then(|| p.scores.top(ext.id(), m.id, param).first())
                    .flatten();
                // The description gets the lines left above the best score.
                let top = pad + 36.0 * s;
                let bottom = if best.is_some() { 44.0 * s } else { pad };
                let line_h = 15.0 * s * 1.25;
                let rows = (((card_h - top - bottom) / line_h).floor() as usize).max(1);
                let mut job = egui::text::LayoutJob::simple(
                    m.description.clone(),
                    regular(15.0 * s),
                    TEXT_2,
                    rect.width() - 2.0 * pad,
                );
                job.wrap.max_rows = rows;
                let g = ui.painter().layout_job(job);
                ui.painter().galley(rect.min + vec2(pad, top), g, TEXT_2);
                if let Some(best) = best {
                    let mut text = format!("Best {}", group_digits(best.score));
                    if let Some(n) = &m.stat_name {
                        text += &format!(" · {n} {}", best.stat);
                    }
                    ui.painter().text(
                        rect.left_bottom() + vec2(pad, -16.0 * s),
                        Align2::LEFT_BOTTOM,
                        text,
                        bold(15.0 * s),
                        GOLD,
                    );
                }
                if v.focus.item(ui, &resp, false, s) {
                    pick = Some(m.id);
                }
            }
        });
        if let Some(m) = pick {
            p.set_mode(m);
        }
    });
}

fn param_pills(ui: &mut Ui, p: &mut Platform, v: &mut View, ext: &Extension) -> bool {
    let s = v.s;
    let Some(m) = ext.mode(p.mode) else {
        return false;
    };
    let Some(name) = &m.param_name else {
        return false;
    };
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0 * s, 10.0 * s);
        let (r, _) = ui.allocate_exact_size(vec2(170.0 * s, 44.0 * s), Sense::hover());
        ui.painter().text(
            r.left_center(),
            Align2::LEFT_CENTER,
            name,
            bold(16.0 * s),
            TEXT_2,
        );
        for &c in &m.param_choices {
            let selected = p.param == c;
            let label = c.to_string();
            let w = (text_width(ui, &label, bold(16.0 * s)) + 32.0 * s).max(80.0 * s);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 44.0 * s), Sense::click());
            let fill = if selected {
                BLUE
            } else if resp.hovered() {
                SURFACE_HI
            } else {
                BUTTON
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same((22.0 * s) as u8), fill);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                bold(16.0 * s),
                if selected { ON_BLUE } else { TEXT },
            );
            if v.focus.item(ui, &resp, false, s) && !selected {
                p.param = c;
                changed = true;
            }
        }
    });
    changed
}

// ---------------------------------------------------------------- lobby

fn lobby(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    let Some(ext) = p.ext().cloned() else { return };
    let me = p.mesh.as_ref().map(|m| m.me);
    let is_host = p.lobby.as_ref().is_some_and(|l| l.is_host());
    let roster = p.lobby.as_ref().and_then(|l| l.roster()).cloned();
    let max = ext.multiplayer().map(|m| m.max_players).unwrap_or(1) as usize;
    let min = ext.multiplayer().map(|m| m.min_players).unwrap_or(1) as usize;

    let side = 360.0 * s;
    let gap = 28.0 * s;
    let wide = ui.available_width() >= 900.0 * s;
    let left_w = if wide {
        ui.available_width() - side - gap
    } else {
        ui.available_width()
    };

    let left = |ui: &mut Ui, p: &mut Platform, v: &mut View| {
        ui.set_width(left_w);
        ui.spacing_mut().item_spacing.y = 18.0 * s;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0 * s;
            if back_button(ui, v, false) {
                p.leave();
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0 * s;
                let title = match &roster {
                    Some(r) => format!(
                        "{}'s Mehfil",
                        r.members.first().map(|m| m.name.as_str()).unwrap_or("?")
                    ),
                    None => "Joining…".into(),
                };
                ui.label(egui::RichText::new(title).font(bold(34.0 * s)).color(TEXT));
                let sub = match &roster {
                    Some(r) => {
                        let mode = ext.mode(r.mode);
                        let mut t = format!(
                            "{} · {}",
                            ext.manifest.game.name,
                            mode.map(|m| m.name.as_str()).unwrap_or("")
                        );
                        if let Some(pn) = mode.and_then(|m| m.param_name.as_ref()) {
                            t += &format!(" · {} {}", r.param, pn.to_lowercase());
                        }
                        t
                    }
                    None => "Asking the host to let you in…".into(),
                };
                ui.label(
                    egui::RichText::new(sub)
                        .font(regular(15.0 * s))
                        .color(TEXT_2),
                );
            });
        });

        if is_host {
            let before = (p.mode, p.param);
            host_mode_pills(ui, p, v, &ext);
            param_pills(ui, p, v, &ext);
            if (p.mode, p.param) != before {
                let (mode, param) = (p.mode, p.param);
                if let Some(l) = &mut p.lobby {
                    l.configure(mode, param);
                }
            }
        }

        let Some(r) = &roster else { return };
        section_label(ui, s, &format!("PLAYERS · {} OF {}", r.members.len(), max));
        let my_team = r
            .members
            .iter()
            .find(|m| Some(m.peer) == me)
            .map(|m| m.team);
        let team_mode = r.mode == 1;
        ui.spacing_mut().item_spacing.y = 10.0 * s;
        for (i, m) in r.members.iter().enumerate() {
            let mine = Some(m.peer) == me;
            let ring = if mine {
                BLUE
            } else if !team_mode || Some(m.team) == my_team {
                GREEN
            } else {
                RED
            };
            let mut note = if i == 0 {
                "Host".to_owned()
            } else {
                "Player".to_owned()
            };
            if mine {
                note += " · this device";
            }
            if team_mode {
                note += &format!(" · team {}", m.team + 1);
            }
            let ping = if mine {
                String::new()
            } else {
                p.mesh
                    .as_ref()
                    .and_then(|mesh| mesh.view().peer(m.peer).and_then(|pe| pe.rtt_ms()))
                    .map(ms)
                    .unwrap_or_else(|| "…".into())
            };
            let name = if mine {
                format!("{} (you)", m.name)
            } else {
                m.name.clone()
            };
            player_row(ui, s, ring, &name, &note, &ping, false);
        }
        if r.members.len() < max {
            player_row(
                ui,
                s,
                BORDER,
                "Waiting for a player…",
                "Open slot",
                "",
                true,
            );
        }
    };

    let right = |ui: &mut Ui, p: &mut Platform, v: &mut View| {
        ui.set_width(if wide { side } else { left_w });
        ui.spacing_mut().item_spacing.y = 14.0 * s;
        if wide {
            ui.add_space(64.0 * s);
        }
        connection_card(ui, p, s, roster.as_ref(), me);
        let w = ui.available_width();
        if is_host {
            let ready = roster.as_ref().is_some_and(|r| r.members.len() >= min);
            if ready {
                if button(ui, v, vec2(w, 60.0 * s), "Start game", Kind::Primary, true)
                    && let Some(l) = &mut p.lobby
                {
                    l.start();
                }
                centered_note(ui, s, "Others can still join until you start.");
            } else {
                centered_note(ui, s, &format!("Waiting for at least {min} players…"));
            }
        } else if roster.is_some() {
            centered_note(ui, s, "Waiting for the host to start…");
        }
        if button(ui, v, vec2(w, 52.0 * s), "Leave", Kind::Secondary, false) {
            p.leave();
        }
    };

    if wide {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| left(ui, p, v));
            ui.vertical(|ui| right(ui, p, v));
        });
    } else {
        ui.vertical(|ui| {
            left(ui, p, v);
            ui.add_space(18.0 * s);
            right(ui, p, v);
        });
    }
}

fn host_mode_pills(ui: &mut Ui, p: &mut Platform, v: &mut View, ext: &Extension) {
    let s = v.s;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0 * s, 10.0 * s);
        let mut pick = None;
        for m in &ext.manifest.modes {
            let selected = p.mode == m.id;
            let w = text_width(ui, &m.name, bold(15.0 * s)) + 32.0 * s;
            if button(
                ui,
                v,
                vec2(w, 40.0 * s),
                &m.name,
                Kind::Tab { selected },
                false,
            ) && !selected
            {
                pick = Some(m.id);
            }
        }
        if let Some(m) = pick {
            p.set_mode(m);
        }
    });
}

fn player_row(ui: &mut Ui, s: f32, ring: Color32, name: &str, note: &str, ping: &str, empty: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0 * s), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::same((14.0 * s) as u8),
        if empty {
            Color32::from_rgb(0x16, 0x19, 0x22)
        } else {
            SURFACE
        },
    );
    let c = pos2(rect.min.x + 40.0 * s, rect.center().y);
    painter.circle(c, 18.0 * s, SURFACE_HI, Stroke::new(4.0 * s, ring));
    let x = c.x + 36.0 * s;
    painter.text(
        pos2(x, rect.center().y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        name,
        bold(18.0 * s),
        if empty { MUTED } else { TEXT },
    );
    painter.text(
        pos2(x, rect.center().y + 2.0 * s),
        Align2::LEFT_TOP,
        note,
        regular(13.0 * s),
        MUTED,
    );
    painter.text(
        rect.right_center() - vec2(20.0 * s, 0.0),
        Align2::RIGHT_CENTER,
        ping,
        bold(14.0 * s),
        TEXT_2,
    );
}

fn centered_note(ui: &mut Ui, s: f32, text: &str) {
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(text)
                .font(regular(14.0 * s))
                .color(MUTED),
        );
    });
}

/// Per-link round trip and share of first arrivals across the lobby's peers.
fn connection_card(
    ui: &mut Ui,
    p: &Platform,
    s: f32,
    roster: Option<&mehfil_net::lobby::Roster>,
    me: Option<mehfil_net::PeerId>,
) {
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(CornerRadius::same((16.0 * s) as u8))
        .inner_margin((22.0 * s) as i8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0 * s;
            ui.label(
                egui::RichText::new("Connection")
                    .font(bold(16.0 * s))
                    .color(TEXT),
            );
            let Some(mesh) = &p.mesh else { return };
            let view = mesh.view();
            let peers: Vec<_> = roster
                .map(|r| {
                    r.members
                        .iter()
                        .filter(|m| Some(m.peer) != me)
                        .map(|m| m.peer)
                        .collect()
                })
                .unwrap_or_default();
            let mut rows: Vec<(&str, f32, u32, u64)> = Vec::new();
            let mut total_first = 0u64;
            for (i, l) in view.links().iter().enumerate() {
                let (mut rtt, mut n, mut first) = (0.0, 0u32, 0u64);
                for id in &peers {
                    if let Some(peer) = view.peer(*id) {
                        for path in peer.paths.iter().filter(|pa| pa.link == i) {
                            if let Some(r) = path.rtt_ms {
                                rtt += r;
                                n += 1;
                            }
                            first += path.first;
                        }
                    }
                }
                total_first += first;
                if n > 0 || first > 0 {
                    rows.push((
                        link_kind(&l.name, l.kind),
                        if n > 0 { rtt / n as f32 } else { f32::NAN },
                        n,
                        first,
                    ));
                }
            }
            if rows.is_empty() {
                ui.label(
                    egui::RichText::new("Waiting for other players to connect.")
                        .font(regular(15.0 * s))
                        .color(TEXT_2),
                );
            }
            for (kind, rtt, _, first) in rows {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(kind)
                            .font(regular(15.0 * s))
                            .color(TEXT_2),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let share = (first * 100).checked_div(total_first).unwrap_or(0);
                        let t = if rtt.is_nan() {
                            format!("first {share}%")
                        } else {
                            format!("{} · first {share}%", ms(rtt))
                        };
                        ui.label(egui::RichText::new(t).font(regular(15.0 * s)).color(GREEN));
                    });
                });
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new("Every move goes out on all links; the fastest copy wins.")
                        .font(regular(13.0 * s))
                        .color(MUTED),
                )
                .wrap(),
            );
        });
}

// ---------------------------------------------------------------- store, settings

fn page_title(ui: &mut Ui, p: &mut Platform, v: &mut View, title: &str, back_first: bool) {
    let s = v.s;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0 * s;
        if back_button(ui, v, back_first) {
            p.page = Page::Home;
        }
        ui.label(egui::RichText::new(title).font(bold(40.0 * s)).color(TEXT));
    });
}

fn card(ui: &mut Ui, s: f32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(CornerRadius::same((16.0 * s) as u8))
        .inner_margin((24.0 * s) as i8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(760.0 * s));
            ui.spacing_mut().item_spacing.y = 12.0 * s;
            add(ui);
        });
}

fn body(ui: &mut Ui, s: f32, text: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .font(regular(16.0 * s))
                .color(TEXT_2),
        )
        .wrap(),
    );
}

fn store(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    use crate::store::{CatalogState, Status, human_size};
    let s = v.s;
    ui.spacing_mut().item_spacing.y = 22.0 * s;
    page_title(ui, p, v, "Get games", false);

    match p.store.catalog.clone() {
        CatalogState::Loading => card(ui, s, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(20.0 * s).color(BLUE));
                ui.label(
                    egui::RichText::new("Loading the list of games…")
                        .font(regular(17.0 * s))
                        .color(TEXT_2),
                );
            });
        }),
        CatalogState::Failed(e) => {
            let mut retry = false;
            card(ui, s, |ui| {
                ui.label(
                    egui::RichText::new("Couldn't load the list of games")
                        .font(bold(22.0 * s))
                        .color(TEXT),
                );
                body(
                    ui,
                    s,
                    &format!("Check the internet connection, then try again. ({e})"),
                );
                let w = text_width(ui, "Try again", bold(17.0 * s)) + 56.0 * s;
                retry = button(ui, v, vec2(w, 52.0 * s), "Try again", Kind::Primary, true);
            });
            if retry {
                p.store.refresh();
            }
        }
        CatalogState::Ready(games) => {
            if games.is_empty() {
                card(ui, s, |ui| body(ui, s, "No games are published yet."));
            }
            let gap = 18.0 * s;
            let cols = ((ui.available_width() + gap) / (380.0 * s + gap))
                .floor()
                .max(1.0);
            let w = ((ui.available_width() - gap * (cols - 1.0)) / cols).floor() - 1.0;
            let mut action: Option<(String, &'static str)> = None;
            let confirm_id = egui::Id::new("confirm-remove");
            let confirming: Option<String> = ui.data(|d| d.get_temp(confirm_id));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                for g in &games {
                    let installed = p.exts.iter().find(|e| e.id() == g.id);
                    let status = p.store.status(g, installed);
                    egui::Frame::new()
                        .fill(SURFACE)
                        .corner_radius(CornerRadius::same((16.0 * s) as u8))
                        .inner_margin((20.0 * s) as i8)
                        .show(ui, |ui| {
                            ui.set_width(w - 40.0 * s);
                            ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 10.0 * s;
                            let (art, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 120.0 * s),
                                Sense::hover(),
                            );
                            let painter = ui.painter_at(art);
                            painter.rect_filled(art, CornerRadius::same((12.0 * s) as u8), BG);
                            arena_art(&painter, art);
                            ui.label(egui::RichText::new(&g.name).font(bold(22.0 * s)).color(TEXT));
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · {} · version {}",
                                    g.players(),
                                    human_size(g.size()),
                                    g.version
                                ))
                                .font(regular(13.0 * s))
                                .color(MUTED),
                            );
                            body(ui, s, &g.description);
                            ui.add_space(4.0 * s);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0 * s;
                                let h = 48.0 * s;
                                let mut btn = |ui: &mut Ui, label: &str, kind: Kind, act: &'static str| {
                                    let bw = text_width(ui, label, bold(17.0 * s)) + 48.0 * s;
                                    if button(ui, v, vec2(bw, h), label, kind, kind == Kind::Primary) {
                                        action = Some((g.id.clone(), act));
                                    }
                                };
                                match &status {
                                    Status::NotInstalled => btn(ui, "Install", Kind::Primary, "install"),
                                    Status::Installing { done, total } => {
                                        let frac = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                                        ui.add(
                                            egui::ProgressBar::new(frac.max(0.05))
                                                .desired_width(ui.available_width())
                                                .desired_height(h)
                                                .fill(BLUE)
                                                .text(
                                                    egui::RichText::new("Installing…")
                                                        .font(bold(16.0 * s))
                                                        .color(ON_BLUE),
                                                )
                                                .corner_radius(CornerRadius::same((14.0 * s) as u8)),
                                        );
                                    }
                                    Status::Installed | Status::UpdateAvailable => {
                                        if status == Status::UpdateAvailable {
                                            btn(ui, "Update", Kind::Primary, "install");
                                            btn(ui, "Play", Kind::Secondary, "play");
                                        } else {
                                            btn(ui, "Play", Kind::Primary, "play");
                                        }
                                        if confirming.as_deref() == Some(g.id.as_str()) {
                                            btn(ui, "Yes, remove", Kind::Secondary, "remove");
                                        } else {
                                            btn(ui, "Remove", Kind::Secondary, "ask-remove");
                                        }
                                    }
                                    Status::Incompatible => body(
                                        ui,
                                        s,
                                        "Needs a different version of Mehfil. Update Mehfil to play it.",
                                    ),
                                    Status::Failed(e) => {
                                        btn(ui, "Try again", Kind::Primary, "install");
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(e)
                                                    .font(regular(13.0 * s))
                                                    .color(RED),
                                            )
                                            .wrap(),
                                        );
                                    }
                                }
                            });
                            });
                        });
                }
            });
            if let Some((id, act)) = action {
                match act {
                    "install" => {
                        if let Some(g) = games.iter().find(|g| g.id == id) {
                            p.store.install(g);
                        }
                    }
                    "play" => {
                        if let Some(i) = p.exts.iter().position(|e| e.id() == id) {
                            p.select(i);
                            p.page = Page::Game;
                        }
                    }
                    "ask-remove" => {
                        ui.data_mut(|d| d.insert_temp(confirm_id, id.clone()));
                    }
                    _ => {
                        ui.data_mut(|d| d.remove::<String>(confirm_id));
                        p.uninstall(&id);
                    }
                }
            }
        }
    }

    // Games put in place by hand, for developers (not on phones, where the
    // folder is private to the app).
    let by_hand = cfg!(not(any(target_os = "android", target_os = "ios")));
    if let Some(dir) = crate::extension::user_extensions_dir().filter(|_| by_hand) {
        card(ui, s, |ui| {
            ui.label(
                egui::RichText::new("Adding a game by hand")
                    .font(bold(16.0 * s))
                    .color(TEXT),
            );
            body(
                ui,
                s,
                "Copy a game's folder (the one with manifest.toml in it) into this folder, then restart Mehfil:",
            );
            ui.label(
                egui::RichText::new(dir.display().to_string())
                    .font(FontId::monospace(14.0 * s))
                    .color(TEXT),
            );
        });
    }
    if !p.ext_errors.is_empty() {
        card(ui, s, |ui| {
            ui.label(
                egui::RichText::new("Games that could not be loaded")
                    .font(bold(18.0 * s))
                    .color(TEXT),
            );
            for e in &p.ext_errors {
                ui.label(egui::RichText::new(e).font(regular(14.0 * s)).color(RED));
            }
        });
    }
}

fn settings(ui: &mut Ui, p: &mut Platform, v: &mut View) {
    let s = v.s;
    ui.spacing_mut().item_spacing.y = 22.0 * s;
    page_title(ui, p, v, "Settings", false);

    card(ui, s, |ui| {
        ui.label(
            egui::RichText::new("Your name")
                .font(bold(18.0 * s))
                .color(TEXT),
        );
        body(ui, s, "Shown to other players nearby.");
        let mut name = p.name.clone();
        let edit = ui.add(
            egui::TextEdit::singleline(&mut name)
                .font(regular(18.0 * s))
                .desired_width(360.0 * s)
                .margin(vec2(14.0 * s, 10.0 * s)),
        );
        if edit.changed() {
            p.rename(name);
        }
        if v.focus.item(ui, &edit, true, s) {
            edit.request_focus();
        }
    });

    card(ui, s, |ui| {
        ui.label(
            egui::RichText::new("Network")
                .font(bold(18.0 * s))
                .color(TEXT),
        );
        body(
            ui,
            s,
            "How moves travel when this device has more than one connection.",
        );
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0 * s, 10.0 * s);
            for (pol, label) in [
                (Policy::All, "All links"),
                (Policy::Adaptive, "Adaptive"),
                (Policy::Best, "Best link only"),
            ] {
                let selected = p.policy == pol;
                let w = text_width(ui, label, bold(15.0 * s)) + 32.0 * s;
                if button(
                    ui,
                    v,
                    vec2(w, 40.0 * s),
                    label,
                    Kind::Tab { selected },
                    selected,
                ) {
                    pick = Some(pol);
                }
            }
        });
        if let Some(pol) = pick {
            p.set_policy(pol);
        }
        let explain = match p.policy {
            Policy::All => {
                "Every move goes out on every link; the fastest copy wins. Lowest lag, most traffic."
            }
            Policy::Adaptive => {
                "All links while they're close; when one is clearly better, the others only stand by."
            }
            Policy::Best => "Only the fastest link carries moves; the others stand by.",
        };
        body(ui, s, explain);
        let label = if p.show_net {
            "Hide network details"
        } else {
            "Show network details"
        };
        let w = text_width(ui, label, bold(17.0 * s)) + 48.0 * s;
        if button(ui, v, vec2(w, 48.0 * s), label, Kind::Secondary, false) {
            p.show_net = !p.show_net;
        }
    });

    card(ui, s, |ui| {
        ui.label(
            egui::RichText::new("Controls")
                .font(bold(18.0 * s))
                .color(TEXT),
        );
        body(
            ui,
            s,
            "Keyboard: WASD moves, the mouse or arrow keys aim and fire, Space dashes, Esc leaves a game.",
        );
        body(
            ui,
            s,
            "Gamepad: left stick moves, right stick aims, right trigger fires, A or left trigger dashes. In menus, the D-pad moves and A selects.",
        );
        body(
            ui,
            s,
            "Touch: drag on the left half to move, on the right half to aim and fire; tap DASH to dash.",
        );
    });

    card(ui, s, |ui| {
        ui.label(
            egui::RichText::new("About")
                .font(bold(18.0 * s))
                .color(TEXT),
        );
        body(ui, s, &format!("Mehfil {}", env!("CARGO_PKG_VERSION")));
    });
}

// ---------------------------------------------------------------- hints

fn hints(ui: &mut Ui, p: &Platform, s: f32) {
    let rect = ui.max_rect();
    ui.painter()
        .hline(rect.x_range(), rect.min.y + 0.5, Stroke::new(1.0, LINE));
    let pad = if p.nav.gamepad {
        ["A", "B", "X", "Y"]
    } else {
        ["Enter", "Esc", "", ""]
    };
    let mut items: Vec<(&str, &str)> = Vec::new();
    let can_host = p.ext().is_some_and(|e| e.multiplayer().is_some()) && p.mesh.is_some();
    match (p.screen, p.page) {
        (Screen::Lobby, _) => {
            items.push((pad[0], "Select"));
            items.push((pad[1], "Leave"));
            if p.nav.gamepad {
                items.push((pad[3], "Network"));
            }
        }
        (_, page) => {
            items.push((pad[0], "Select"));
            if page != Page::Home {
                items.push((pad[1], "Back"));
            }
            if p.nav.gamepad && can_host && page != Page::Settings {
                items.push((pad[2], "Host"));
            }
            if p.nav.gamepad && page != Page::Settings {
                items.push((pad[3], "Settings"));
            }
        }
    }
    if !p.nav.gamepad {
        items.push(("Arrows", "Move"));
    }
    let mut x = rect.max.x - 32.0 * s;
    for (key, label) in items.iter().rev() {
        let lw = text_width(ui, label, regular(15.0 * s));
        x -= lw;
        ui.painter().text(
            pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            *label,
            regular(15.0 * s),
            TEXT_2,
        );
        let kw = (text_width(ui, key, bold(13.0 * s)) + 14.0 * s).max(26.0 * s);
        x -= 8.0 * s + kw;
        let kr = Rect::from_center_size(pos2(x + kw / 2.0, rect.center().y), vec2(kw, 26.0 * s));
        ui.painter()
            .rect_filled(kr, CornerRadius::same((13.0 * s) as u8), ART_WALL);
        ui.painter().text(
            kr.center(),
            Align2::CENTER_CENTER,
            *key,
            bold(13.0 * s),
            TEXT,
        );
        x -= 26.0 * s;
    }
}

/// A round-trip time for people: "<1 ms" rather than "0 ms".
fn ms(v: f32) -> String {
    if v < 1.0 {
        "<1 ms".into()
    } else {
        format!("{v:.0} ms")
    }
}
