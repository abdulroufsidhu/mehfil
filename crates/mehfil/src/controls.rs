//! Control bindings: which keys, mouse buttons and gamepad controls drive
//! each of a game's actions.
//!
//! Games declare their actions in their manifest ([`ActionDecl`]); the
//! platform binds devices to them, so a game never sees a key or a gamepad.
//! A binding comes from the first of:
//!
//! 1. the player's choice for that action in that game (set from the
//!    game's pause menu);
//! 2. the player's global choice for the action's slot (set in Settings:
//!    "Skill 2 is F in every game");
//! 3. the game's own default, from its manifest;
//! 4. the platform's default for the slot.
//!
//! Saved as TOML in the app's data folder, or in local storage on the web.

use std::collections::BTreeMap;

use bevy::prelude::{GamepadButton, KeyCode, MouseButton};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// One key, mouse button or gamepad button.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Control {
    Key(KeyCode),
    Mouse(MouseButton),
    Pad(GamepadButton),
}

macro_rules! keys {
    ($($code:ident $id:literal $label:literal),* $(,)?) => {
        &[$((Control::Key(KeyCode::$code), $id, $label)),*]
    };
}

/// Every control that can be bound: (control, saved name, label).
/// Esc, Back, F3 and the gamepad's Start and Home buttons are kept for the
/// platform (menu and network panel) and are not here.
const KEYS: &[(Control, &str, &str)] = keys![
    KeyA "A" "A", KeyB "B" "B", KeyC "C" "C", KeyD "D" "D", KeyE "E" "E",
    KeyF "F" "F", KeyG "G" "G", KeyH "H" "H", KeyI "I" "I", KeyJ "J" "J",
    KeyK "K" "K", KeyL "L" "L", KeyM "M" "M", KeyN "N" "N", KeyO "O" "O",
    KeyP "P" "P", KeyQ "Q" "Q", KeyR "R" "R", KeyS "S" "S", KeyT "T" "T",
    KeyU "U" "U", KeyV "V" "V", KeyW "W" "W", KeyX "X" "X", KeyY "Y" "Y",
    KeyZ "Z" "Z",
    Digit0 "0" "0", Digit1 "1" "1", Digit2 "2" "2", Digit3 "3" "3", Digit4 "4" "4",
    Digit5 "5" "5", Digit6 "6" "6", Digit7 "7" "7", Digit8 "8" "8", Digit9 "9" "9",
    F1 "F1" "F1", F2 "F2" "F2", F4 "F4" "F4", F5 "F5" "F5", F6 "F6" "F6",
    F7 "F7" "F7", F8 "F8" "F8", F9 "F9" "F9", F10 "F10" "F10", F11 "F11" "F11",
    F12 "F12" "F12",
    ArrowUp "Up" "↑", ArrowDown "Down" "↓", ArrowLeft "Left" "←", ArrowRight "Right" "→",
    Space "Space" "Space", Enter "Enter" "Enter", Tab "Tab" "Tab",
    ShiftLeft "ShiftLeft" "Shift", ShiftRight "ShiftRight" "R Shift",
    ControlLeft "CtrlLeft" "Ctrl", ControlRight "CtrlRight" "R Ctrl",
    AltLeft "AltLeft" "Alt", AltRight "AltRight" "R Alt",
    CapsLock "CapsLock" "Caps",
    Backquote "Backquote" "`", Minus "Minus" "-", Equal "Equal" "=",
    BracketLeft "BracketLeft" "[", BracketRight "BracketRight" "]",
    Backslash "Backslash" "\\", Semicolon "Semicolon" ";", Quote "Quote" "'",
    Comma "Comma" ",", Period "Period" ".", Slash "Slash" "/",
    Insert "Insert" "Ins", Home "Home" "Home", End "End" "End",
    PageUp "PageUp" "PgUp", PageDown "PageDown" "PgDn",
    Numpad0 "Num0" "Num 0", Numpad1 "Num1" "Num 1", Numpad2 "Num2" "Num 2",
    Numpad3 "Num3" "Num 3", Numpad4 "Num4" "Num 4", Numpad5 "Num5" "Num 5",
    Numpad6 "Num6" "Num 6", Numpad7 "Num7" "Num 7", Numpad8 "Num8" "Num 8",
    Numpad9 "Num9" "Num 9", NumpadEnter "NumEnter" "Num Enter",
];

const OTHERS: &[(Control, &str, &str)] = &[
    (Control::Mouse(MouseButton::Left), "MouseLeft", "Left click"),
    (
        Control::Mouse(MouseButton::Right),
        "MouseRight",
        "Right click",
    ),
    (
        Control::Mouse(MouseButton::Middle),
        "MouseMiddle",
        "Middle click",
    ),
    (Control::Mouse(MouseButton::Back), "MouseBack", "Mouse 4"),
    (
        Control::Mouse(MouseButton::Forward),
        "MouseForward",
        "Mouse 5",
    ),
    // Gamepad buttons, named as on the most common layout.
    (Control::Pad(GamepadButton::South), "PadA", "A"),
    (Control::Pad(GamepadButton::East), "PadB", "B"),
    (Control::Pad(GamepadButton::West), "PadX", "X"),
    (Control::Pad(GamepadButton::North), "PadY", "Y"),
    (Control::Pad(GamepadButton::LeftTrigger), "PadLB", "LB"),
    (Control::Pad(GamepadButton::RightTrigger), "PadRB", "RB"),
    (Control::Pad(GamepadButton::LeftTrigger2), "PadLT", "LT"),
    (Control::Pad(GamepadButton::RightTrigger2), "PadRT", "RT"),
    (Control::Pad(GamepadButton::LeftThumb), "PadLS", "LS"),
    (Control::Pad(GamepadButton::RightThumb), "PadRS", "RS"),
    (Control::Pad(GamepadButton::Select), "PadView", "View"),
    (Control::Pad(GamepadButton::DPadUp), "PadUp", "D-pad ↑"),
    (Control::Pad(GamepadButton::DPadDown), "PadDown", "D-pad ↓"),
    (Control::Pad(GamepadButton::DPadLeft), "PadLeft", "D-pad ←"),
    (
        Control::Pad(GamepadButton::DPadRight),
        "PadRight",
        "D-pad →",
    ),
];

fn table() -> impl Iterator<Item = &'static (Control, &'static str, &'static str)> {
    KEYS.iter().chain(OTHERS)
}

impl Control {
    pub fn is_pad(self) -> bool {
        matches!(self, Control::Pad(_))
    }

    /// Whether it can be bound at all (see [`KEYS`]).
    pub fn bindable(self) -> bool {
        table().any(|t| t.0 == self)
    }

    /// The name it is saved under.
    pub fn id(self) -> &'static str {
        table().find(|t| t.0 == self).map(|t| t.1).unwrap_or("?")
    }

    /// What to show the player.
    pub fn label(self) -> &'static str {
        table().find(|t| t.0 == self).map(|t| t.2).unwrap_or("?")
    }

    pub fn parse(id: &str) -> Option<Self> {
        table().find(|t| t.1 == id).map(|t| t.0)
    }
}

impl Serialize for Control {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}

/// A list of controls, skipping names this version does not know (a newer
/// version's, or a typo) rather than refusing the whole file.
fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Control>, D::Error> {
    let names = Vec::<String>::deserialize(d)?;
    Ok(names.iter().filter_map(|n| Control::parse(n)).collect())
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    /// Movement: the input's move stick.
    Stick,
    /// A direction and distance from the player: the input's aim.
    Aim,
    /// On or off: one bit of the input's buttons.
    Button,
}

/// One action, as a game's manifest declares it:
///
/// ```toml
/// [[actions]]
/// id = "grenade"
/// name = "Grenade"
/// kind = "button"
/// bit = 2
/// keys = ["Q"]      # optional defaults; the platform's otherwise
/// pad = ["PadX"]
/// ```
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ActionDecl {
    pub id: String,
    pub name: String,
    pub kind: ActionKind,
    /// Buttons: which bit of the input's buttons (0 is the main action,
    /// also pressed by aiming when the player asks for that).
    #[serde(default)]
    pub bit: u8,
    #[serde(default, deserialize_with = "lenient")]
    pub keys: Vec<Control>,
    #[serde(default, deserialize_with = "lenient")]
    pub pad: Vec<Control>,
    /// Buttons: how a touch screen casts it. Aimed casts put the aim where
    /// the player drags, then press the button when they let go.
    #[serde(default)]
    pub cast: Cast,
    /// Aimed casts: how far, in world units, a full drag reaches.
    #[serde(default)]
    pub range: f32,
}

/// How a button is cast from a touch screen.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Cast {
    /// Pressed while held.
    #[default]
    Tap,
    /// Dragged to pick a direction.
    Direction,
    /// Dragged to pick a spot, up to `range` away.
    Point,
}

/// How the player likes aimed skills cast on touch screens.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CastMode {
    /// Drag to aim and let go to cast; a plain tap casts at once. Drag onto
    /// Cancel to change your mind.
    #[default]
    Aim,
    /// Every tap casts at once, where you are aiming.
    Quick,
}

/// Touch screen settings, for every game.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TouchSettings {
    /// Button size, in percent.
    pub size: u8,
    /// Button opacity, in percent.
    pub opacity: u8,
    /// Move on the right, aim and skills on the left.
    pub left_handed: bool,
    /// Sticks stay where the layout puts them, rather than appearing under
    /// the thumb.
    pub fixed_sticks: bool,
    pub cast: CastMode,
}

impl Default for TouchSettings {
    fn default() -> Self {
        Self {
            size: 100,
            opacity: 85,
            left_handed: false,
            fixed_sticks: false,
            cast: CastMode::Aim,
        }
    }
}

/// Where the player put one touch control: its centre as a fraction of the
/// screen, and its size relative to the default.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    #[serde(default = "one")]
    pub size: f32,
}

fn one() -> f32 {
    1.0
}

impl ActionDecl {
    fn new(id: &str, name: &str, kind: ActionKind, bit: u8) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            bit,
            keys: Vec::new(),
            pad: Vec::new(),
            cast: Cast::Tap,
            range: 0.0,
        }
    }

    /// The slot its global binding is kept under.
    pub fn slot(&self) -> String {
        match self.kind {
            ActionKind::Stick => "move".into(),
            ActionKind::Aim => "aim".into(),
            ActionKind::Button => format!("button{}", self.bit),
        }
    }

    pub fn mask(&self) -> u16 {
        match self.kind {
            ActionKind::Button => 1 << self.bit.min(15),
            _ => 0,
        }
    }
}

/// Checks a manifest's actions: buttons within the 16 bits, no bit or id
/// used twice, at most one stick and one aim.
pub fn validate(actions: &[ActionDecl]) -> Result<(), String> {
    let mut bits = 0u16;
    for (i, a) in actions.iter().enumerate() {
        if actions[..i].iter().any(|b| b.id == a.id) {
            return Err(format!("action \"{}\" is declared twice", a.id));
        }
        match a.kind {
            ActionKind::Button if a.bit > 15 => {
                return Err(format!("action \"{}\": bit must be 0 to 15", a.id));
            }
            ActionKind::Button if bits & a.mask() != 0 => {
                return Err(format!("action \"{}\": bit {} is taken", a.id, a.bit));
            }
            ActionKind::Button => bits |= a.mask(),
            k if actions[..i].iter().any(|b| b.kind == k) => {
                return Err(format!("action \"{}\": only one {k:?} is supported", a.id));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The actions of a game whose manifest declares none: the original fixed
/// layout (move, aim, fire and four skills).
pub fn legacy_actions() -> Vec<ActionDecl> {
    use ActionKind::*;
    vec![
        ActionDecl::new("move", "Move", Stick, 0),
        ActionDecl::new("aim", "Aim", Aim, 0),
        ActionDecl::new("fire", "Fire", Button, 0),
        ActionDecl::new("skill1", "Skill 1", Button, 1),
        ActionDecl::new("skill2", "Skill 2", Button, 2),
        ActionDecl::new("skill3", "Skill 3", Button, 3),
        ActionDecl::new("skill4", "Skill 4", Button, 4),
    ]
}

/// The slots Settings offers, as actions whose ids are the slots.
pub fn global_actions() -> Vec<ActionDecl> {
    use ActionKind::*;
    let mut v = vec![
        ActionDecl::new("move", "Move", Stick, 0),
        ActionDecl::new("aim", "Aim", Aim, 0),
        ActionDecl::new("button0", "Main action (fire)", Button, 0),
    ];
    for i in 1..=4u8 {
        v.push(ActionDecl::new(
            &format!("button{i}"),
            &format!("Skill {i}"),
            Button,
            i,
        ));
    }
    for i in 5..=8u8 {
        v.push(ActionDecl::new(
            &format!("button{i}"),
            &format!("Extra {}", i - 4),
            Button,
            i,
        ));
    }
    v
}

/// Which gamepad stick drives a stick or aim action.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stick {
    #[default]
    None,
    Left,
    Right,
}

impl Stick {
    pub fn label(self) -> &'static str {
        match self {
            Stick::None => "None",
            Stick::Left => "Left stick",
            Stick::Right => "Right stick",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Stick::Left => Stick::Right,
            Stick::Right => Stick::None,
            Stick::None => Stick::Left,
        }
    }
}

/// What drives one action.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Binding {
    /// Keyboard keys and mouse buttons.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Control>,
    /// Gamepad buttons.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Vec::is_empty")]
    pub pad: Vec<Control>,
    /// Sticks and aim: up, down, left, right.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dirs: Vec<Binding>,
    /// Sticks and aim: which gamepad stick.
    pub stick: Stick,
    /// Aim: the mouse pointer aims.
    pub mouse: bool,
    /// Aim: aiming with keys also presses the main action (bit 0).
    pub keys_fire: bool,
    /// Aim: aiming with the stick also presses the main action.
    pub stick_fires: bool,
}

pub const DIR_NAMES: [&str; 4] = ["Up", "Down", "Left", "Right"];

/// Which part of a binding: the action itself, or one direction of a stick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Whole,
    Dir(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Device {
    /// Keyboard and mouse.
    Keys,
    Pad,
}

/// How many controls of a device one part can hold.
pub fn slots(part: Part, device: Device) -> usize {
    match (part, device) {
        (Part::Whole, Device::Keys) => 3,
        (Part::Whole, Device::Pad) => 2,
        (Part::Dir(_), Device::Keys) => 2,
        (Part::Dir(_), Device::Pad) => 1,
    }
}

impl Binding {
    fn list(&mut self, part: Part, device: Device) -> Option<&mut Vec<Control>> {
        let b = match part {
            Part::Whole => self,
            Part::Dir(i) => {
                if self.dirs.len() < 4 {
                    self.dirs.resize(4, Binding::default());
                }
                self.dirs.get_mut(i)?
            }
        };
        Some(match device {
            Device::Keys => &mut b.keys,
            Device::Pad => &mut b.pad,
        })
    }

    pub fn get(&self, part: Part, device: Device) -> &[Control] {
        let b = match part {
            Part::Whole => Some(self),
            Part::Dir(i) => self.dirs.get(i),
        };
        match (b, device) {
            (Some(b), Device::Keys) => &b.keys,
            (Some(b), Device::Pad) => &b.pad,
            (None, _) => &[],
        }
    }

    /// Every (part, device, slot) that holds `c`.
    fn find(&self, c: Control) -> Vec<(Part, Device, usize)> {
        let mut out = Vec::new();
        let parts = std::iter::once(Part::Whole).chain((0..self.dirs.len()).map(Part::Dir));
        for part in parts {
            for device in [Device::Keys, Device::Pad] {
                for (i, x) in self.get(part, device).iter().enumerate() {
                    if *x == c {
                        out.push((part, device, i));
                    }
                }
            }
        }
        out
    }
}

fn keys(list: &[KeyCode]) -> Vec<Control> {
    list.iter().map(|&k| Control::Key(k)).collect()
}

fn pads(list: &[GamepadButton]) -> Vec<Control> {
    list.iter().map(|&b| Control::Pad(b)).collect()
}

fn dir(k: KeyCode, pad: Option<GamepadButton>) -> Binding {
    Binding {
        keys: vec![Control::Key(k)],
        pad: pad.map(Control::Pad).into_iter().collect(),
        ..Default::default()
    }
}

/// The platform's own default for a kind of action (and bit, for buttons).
pub fn platform_default(kind: ActionKind, bit: u8) -> Binding {
    use GamepadButton as G;
    use KeyCode as K;
    match kind {
        ActionKind::Stick => Binding {
            dirs: vec![
                dir(K::KeyW, Some(G::DPadUp)),
                dir(K::KeyS, Some(G::DPadDown)),
                dir(K::KeyA, Some(G::DPadLeft)),
                dir(K::KeyD, Some(G::DPadRight)),
            ],
            stick: Stick::Left,
            ..Default::default()
        },
        // The arrow keys are a second stick: hold one to aim and fire. That
        // keeps games playable on laptops whose touchpad switches off while
        // keys are held.
        ActionKind::Aim => Binding {
            dirs: vec![
                dir(K::ArrowUp, None),
                dir(K::ArrowDown, None),
                dir(K::ArrowLeft, None),
                dir(K::ArrowRight, None),
            ],
            stick: Stick::Right,
            mouse: true,
            keys_fire: true,
            stick_fires: false,
            ..Default::default()
        },
        ActionKind::Button => {
            let (k, m, p): (&[K], &[MouseButton], &[G]) = match bit {
                0 => (
                    &[],
                    &[MouseButton::Left],
                    &[G::RightTrigger2, G::RightTrigger],
                ),
                1 => (
                    &[K::Space, K::ShiftLeft],
                    &[MouseButton::Right],
                    &[G::South, G::LeftTrigger2],
                ),
                2 => (&[K::KeyQ], &[], &[G::West]),
                3 => (&[K::KeyE], &[], &[G::North]),
                4 => (&[K::KeyR], &[], &[G::East]),
                5 => (&[K::KeyF], &[], &[G::LeftTrigger]),
                6 => (&[K::KeyC], &[], &[G::LeftThumb]),
                7 => (&[K::KeyV], &[], &[G::RightThumb]),
                8 => (&[K::Tab], &[], &[G::Select]),
                _ => (&[], &[], &[]),
            };
            let mut keys = keys(k);
            keys.extend(m.iter().map(|&b| Control::Mouse(b)));
            Binding {
                keys,
                pad: pads(p),
                ..Default::default()
            }
        }
    }
}

/// Where a binding came from, to show the player.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The player set it for this game.
    Game,
    /// The player set it in Settings.
    Global,
    /// Nobody changed it.
    Default,
}

/// Whose bindings are being edited.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Scope {
    Global,
    Game(String),
}

/// One control waiting to be set by the next key or button pressed.
#[derive(Clone, PartialEq, Debug)]
pub struct Capture {
    pub scope: Scope,
    pub action: String,
    pub part: Part,
    pub device: Device,
    pub slot: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Controls {
    /// Gamepad stick dead zone, in percent.
    pub deadzone: u8,
    /// Global bindings by slot (see [`ActionDecl::slot`]).
    pub global: BTreeMap<String, Binding>,
    /// Per-game bindings: game id → action id → binding.
    pub games: BTreeMap<String, BTreeMap<String, Binding>>,
    pub touch: TouchSettings,
    /// Per-game touch layouts: game id → control id (an action's, or
    /// "move" and "aim" for fixed sticks) → where it is.
    pub layouts: BTreeMap<String, BTreeMap<String, Placed>>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            deadzone: 15,
            global: BTreeMap::new(),
            games: BTreeMap::new(),
            touch: TouchSettings::default(),
            layouts: BTreeMap::new(),
        }
    }
}

impl Controls {
    pub fn load() -> Self {
        storage::read()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        match toml::to_string(self) {
            Ok(text) => storage::write(&text),
            Err(e) => eprintln!("mehfil: could not save controls: {e}"),
        }
    }

    /// The binding an action has in a scope, and where it came from.
    pub fn binding(&self, scope: &Scope, a: &ActionDecl) -> (Binding, Source) {
        if let Scope::Game(game) = scope
            && let Some(b) = self.games.get(game).and_then(|g| g.get(&a.id))
        {
            return (b.clone(), Source::Game);
        }
        if let Some(b) = self.global.get(&a.slot()) {
            return (b.clone(), Source::Global);
        }
        if matches!(scope, Scope::Game(_)) && (!a.keys.is_empty() || !a.pad.is_empty()) {
            return (
                Binding {
                    keys: a.keys.clone(),
                    pad: a.pad.clone(),
                    ..Default::default()
                },
                Source::Default,
            );
        }
        (platform_default(a.kind, a.bit), Source::Default)
    }

    fn store(&mut self, scope: &Scope, a: &ActionDecl, b: Binding) {
        match scope {
            Scope::Global => {
                self.global.insert(a.slot(), b);
            }
            Scope::Game(game) => {
                self.games
                    .entry(game.clone())
                    .or_default()
                    .insert(a.id.clone(), b);
            }
        }
    }

    /// Sets any part of an action's binding (toggles, stick choice).
    pub fn edit(&mut self, scope: &Scope, a: &ActionDecl, f: impl FnOnce(&mut Binding)) {
        let (mut b, _) = self.binding(scope, a);
        f(&mut b);
        self.store(scope, a, b);
        self.save();
    }

    /// Back to what the action would have without this scope's choice.
    pub fn reset(&mut self, scope: &Scope, a: &ActionDecl) {
        match scope {
            Scope::Global => {
                self.global.remove(&a.slot());
            }
            Scope::Game(game) => {
                if let Some(g) = self.games.get_mut(game) {
                    g.remove(&a.id);
                    if g.is_empty() {
                        self.games.remove(game);
                    }
                }
            }
        }
        self.save();
    }

    pub fn reset_all(&mut self, scope: &Scope) {
        match scope {
            Scope::Global => self.global.clear(),
            Scope::Game(game) => {
                self.games.remove(game);
            }
        }
        self.save();
    }

    /// Puts `c` where `cap` points. If another action in the same scope
    /// already uses it, the two swap: that action gets what this slot had.
    pub fn assign(&mut self, actions: &[ActionDecl], cap: &Capture, c: Control) {
        let Some(target) = actions.iter().find(|a| a.id == cap.action) else {
            return;
        };
        let mut target_b = self.binding(&cap.scope, target).0;
        let old = target_b.get(cap.part, cap.device).get(cap.slot).copied();
        if old == Some(c) {
            return;
        }
        // Take `c` from wherever else it is, giving back the old control.
        for a in actions {
            let same = a.id == target.id;
            let mut b = if same {
                target_b.clone()
            } else {
                self.binding(&cap.scope, a).0
            };
            let hits = b.find(c);
            if hits.is_empty() {
                continue;
            }
            for &(part, device, i) in hits.iter().rev() {
                let Some(list) = b.list(part, device) else {
                    continue;
                };
                match old {
                    Some(o) if o.is_pad() == c.is_pad() => list[i] = o,
                    _ => {
                        list.remove(i);
                    }
                }
            }
            if same {
                target_b = b;
            } else {
                self.store(&cap.scope, a, b);
            }
        }
        if let Some(list) = target_b.list(cap.part, cap.device) {
            if cap.slot < list.len() {
                list[cap.slot] = c;
            } else {
                list.push(c);
            }
        }
        self.store(&cap.scope, target, target_b);
        self.save();
    }

    /// Empties the slot `cap` points at.
    pub fn clear(&mut self, actions: &[ActionDecl], cap: &Capture) {
        let Some(a) = actions.iter().find(|a| a.id == cap.action) else {
            return;
        };
        let (mut b, _) = self.binding(&cap.scope, a);
        if let Some(list) = b.list(cap.part, cap.device)
            && cap.slot < list.len()
        {
            list.remove(cap.slot);
        }
        self.store(&cap.scope, a, b);
        self.save();
    }

    /// Everything the input code needs for one game, resolved.
    pub fn live(&self, game: &str, actions: &[ActionDecl]) -> Live {
        let scope = Scope::Game(game.to_owned());
        let mut live = Live {
            deadzone: self.deadzone as f32 / 100.0,
            ..Default::default()
        };
        for a in actions {
            let (b, _) = self.binding(&scope, a);
            match a.kind {
                ActionKind::Stick => live.mv = Some(b),
                ActionKind::Aim => live.aim = Some(b),
                ActionKind::Button => live.buttons.push((a.mask(), b)),
            }
        }
        live
    }
}

/// One game's bindings, ready for the input code.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub mv: Option<Binding>,
    pub aim: Option<Binding>,
    /// (bit mask, binding).
    pub buttons: Vec<(u16, Binding)>,
    /// Gamepad stick dead zone, 0 to 1.
    pub deadzone: f32,
}

impl Live {
    /// The first control bound to a button, to label it on screen.
    pub fn label(&self, mask: u16, pad: bool) -> Option<&'static str> {
        let (_, b) = self.buttons.iter().find(|(m, _)| *m == mask)?;
        let list = if pad { &b.pad } else { &b.keys };
        list.first().map(|c| c.label())
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod storage {
    use std::path::PathBuf;

    fn path() -> Option<PathBuf> {
        crate::extension::data_dir().map(|d| d.join("controls.toml"))
    }

    pub fn read() -> Option<String> {
        std::fs::read_to_string(path()?).ok()
    }

    pub fn write(text: &str) {
        let Some(path) = path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("toml.part");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)) {
            eprintln!("mehfil: could not save controls: {e}");
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod storage {
    const KEY: &str = "mehfil.controls";

    fn local() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    pub fn read() -> Option<String> {
        local()?.get_item(KEY).ok()?
    }

    pub fn write(text: &str) {
        if let Some(s) = local() {
            let _ = s.set_item(KEY, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Scope {
        Scope::Game("g".into())
    }

    fn cap(scope: Scope, action: &str, part: Part, device: Device, slot: usize) -> Capture {
        Capture {
            scope,
            action: action.into(),
            part,
            device,
            slot,
        }
    }

    #[test]
    fn names_round_trip_and_reserved_keys_are_left_out() {
        for (c, id, _) in table() {
            assert_eq!(Control::parse(id), Some(*c), "{id}");
        }
        for k in [KeyCode::Escape, KeyCode::F3, KeyCode::BrowserBack] {
            assert!(!Control::Key(k).bindable());
        }
        assert!(!Control::Pad(GamepadButton::Start).bindable());
    }

    #[test]
    fn game_beats_global_beats_manifest_beats_platform() {
        let mut c = Controls::default();
        let mut a = ActionDecl::new("grenade", "Grenade", ActionKind::Button, 2);
        assert_eq!(c.binding(&game(), &a).0.keys, keys(&[KeyCode::KeyQ]));
        a.keys = keys(&[KeyCode::KeyG]);
        assert_eq!(c.binding(&game(), &a).0.keys, keys(&[KeyCode::KeyG]));
        c.global.insert(
            "button2".into(),
            Binding {
                keys: keys(&[KeyCode::KeyF]),
                ..Default::default()
            },
        );
        assert_eq!(
            c.binding(&game(), &a),
            (
                Binding {
                    keys: keys(&[KeyCode::KeyF]),
                    ..Default::default()
                },
                Source::Global
            )
        );
        c.store(
            &game(),
            &a,
            Binding {
                keys: keys(&[KeyCode::KeyZ]),
                ..Default::default()
            },
        );
        assert_eq!(c.binding(&game(), &a).1, Source::Game);
        // Another game is untouched by this one's choice.
        assert_eq!(
            c.binding(&Scope::Game("other".into()), &a).1,
            Source::Global
        );
    }

    #[test]
    fn taking_a_used_key_swaps() {
        let mut c = Controls::default();
        let actions = legacy_actions();
        // Skill 2 (Q) takes E from skill 3: skill 3 gets Q.
        c.assign(
            &actions,
            &cap(game(), "skill2", Part::Whole, Device::Keys, 0),
            Control::Key(KeyCode::KeyE),
        );
        let live = c.live("g", &actions);
        assert_eq!(live.label(1 << 2, false), Some("E"));
        assert_eq!(live.label(1 << 3, false), Some("Q"));
        // A movement key taken by a button: the direction gets the old key.
        c.assign(
            &actions,
            &cap(game(), "skill4", Part::Whole, Device::Keys, 0),
            Control::Key(KeyCode::KeyW),
        );
        let live = c.live("g", &actions);
        assert_eq!(
            live.mv.as_ref().unwrap().dirs[0].keys,
            keys(&[KeyCode::KeyR])
        );
        // Keys never end up on the gamepad list.
        assert!(
            live.buttons
                .iter()
                .all(|(_, b)| b.pad.iter().all(|x| x.is_pad()))
        );
        // Global choices are separate.
        assert!(c.global.is_empty());
    }

    #[test]
    fn validates_and_survives_a_save() {
        let mut v = legacy_actions();
        assert!(validate(&v).is_ok());
        v.push(ActionDecl::new("dup", "Dup", ActionKind::Button, 2));
        assert!(validate(&v).is_err());
        let mut c = Controls::default();
        c.assign(
            &legacy_actions(),
            &cap(Scope::Global, "skill1", Part::Whole, Device::Pad, 1),
            Control::Pad(GamepadButton::RightThumb),
        );
        let text = toml::to_string(&c).unwrap();
        assert_eq!(toml::from_str::<Controls>(&text).unwrap(), c);
        // Unknown names are skipped, not fatal.
        let odd: Controls =
            toml::from_str("[global.button1]\nkeys = [\"Space\", \"Warp\"]\n").unwrap();
        assert_eq!(odd.global["button1"].keys, keys(&[KeyCode::Space]));
    }
}
