//! Finding and describing installed games (extensions).
//!
//! An extension is a folder holding `manifest.toml`, the game's WebAssembly
//! module and any assets. Mehfil ships without games: they are installed from
//! the catalog (see [`crate::store`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

#[derive(Deserialize, Clone, Debug)]
pub struct Manifest {
    pub game: GameInfo,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub modes: Vec<Mode>,
    /// The game's controls. None declared: the original fixed layout.
    #[serde(default)]
    pub actions: Vec<crate::controls::ActionDecl>,
}

impl Manifest {
    /// The game's actions, or the original fixed layout if it declares none.
    pub fn actions(&self) -> Vec<crate::controls::ActionDecl> {
        if self.actions.is_empty() {
            crate::controls::legacy_actions()
        } else {
            self.actions.clone()
        }
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct GameInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub abi: u32,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub description: String,
}

fn default_entry() -> String {
    "game.wasm".into()
}

/// What a game asks the platform for. Anything not asked for is not provided:
/// a game without `multiplayer` never gets the networking functions at all.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct Capabilities {
    pub multiplayer: Option<Multiplayer>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Multiplayer {
    #[serde(default = "one")]
    pub min_players: u8,
    pub max_players: u8,
}

fn one() -> u8 {
    1
}

#[derive(Deserialize, Clone, Debug)]
pub struct Mode {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Name of the mode's single tunable number, if it has one.
    pub param_name: Option<String>,
    #[serde(default)]
    pub param_default: u32,
    #[serde(default)]
    pub param_choices: Vec<u32>,
    /// Keep a high-score table for this mode (the game reports results
    /// through `mehfil_result`).
    #[serde(default)]
    pub scores: bool,
    /// What the second number of a result means, such as "Wave".
    pub stat_name: Option<String>,
}

/// Where an extension's files live.
#[derive(Clone, Debug)]
pub enum Source {
    /// An installed extension folder.
    Dir(PathBuf),
    /// Compiled into the platform (feature `builtin`, for offline builds).
    Embedded { wasm: &'static [u8] },
    /// Downloaded into memory: the browser, which has no folders.
    Memory {
        files: Arc<HashMap<String, Vec<u8>>>,
    },
}

#[derive(Clone, Debug)]
pub struct Extension {
    pub manifest: Manifest,
    pub source: Source,
}

impl Extension {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(dir.join("manifest.toml"))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let manifest = parse_manifest(&text).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self {
            manifest,
            source: Source::Dir(dir.to_owned()),
        })
    }

    pub fn embedded(manifest: &str, wasm: &'static [u8]) -> Result<Self, String> {
        Ok(Self {
            manifest: parse_manifest(manifest)?,
            source: Source::Embedded { wasm },
        })
    }

    pub fn in_memory(manifest: &str, files: HashMap<String, Vec<u8>>) -> Result<Self, String> {
        Ok(Self {
            manifest: parse_manifest(manifest)?,
            source: Source::Memory {
                files: Arc::new(files),
            },
        })
    }

    pub fn id(&self) -> &str {
        &self.manifest.game.id
    }

    pub fn wasm(&self) -> Result<Vec<u8>, String> {
        match &self.source {
            Source::Dir(dir) => {
                let path = dir.join(&self.manifest.game.entry);
                std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
            }
            Source::Embedded { wasm } => Ok(wasm.to_vec()),
            Source::Memory { files } => files
                .get(&self.manifest.game.entry)
                .cloned()
                .ok_or_else(|| format!("{} is missing", self.manifest.game.entry)),
        }
    }

    pub fn multiplayer(&self) -> Option<&Multiplayer> {
        self.manifest.capabilities.multiplayer.as_ref()
    }

    pub fn mode(&self, id: u32) -> Option<&Mode> {
        self.manifest.modes.iter().find(|m| m.id == id)
    }
}

fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let manifest: Manifest = toml::from_str(text).map_err(|e| format!("bad manifest: {e}"))?;
    if manifest.game.abi != mehfil_abi::ABI_VERSION {
        return Err(format!(
            "{}: needs platform ABI {}, this platform has {}",
            manifest.game.id,
            manifest.game.abi,
            mehfil_abi::ABI_VERSION
        ));
    }
    if let Some(mp) = &manifest.capabilities.multiplayer {
        if mp.max_players as usize > mehfil_abi::MAX_PLAYERS || mp.max_players < mp.min_players {
            return Err(format!("{}: invalid player counts", manifest.game.id));
        }
    }
    crate::controls::validate(&manifest.actions)
        .map_err(|e| format!("{}: {e}", manifest.game.id))?;
    Ok(manifest)
}

/// Games compiled into the platform (feature `builtin`, after `cargo xtask dist`).
fn builtin() -> Vec<Extension> {
    #[cfg(feature = "builtin")]
    {
        macro_rules! dist {
            ($id:literal, $file:literal) => {
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../dist/extensions/",
                    $id,
                    "/",
                    $file
                )
            };
        }
        match Extension::embedded(
            include_str!(dist!("mehfil.shooter", "manifest.toml")),
            include_bytes!(dist!("mehfil.shooter", "game.wasm")),
        ) {
            Ok(e) => return vec![e],
            Err(e) => eprintln!("mehfil: built-in shooter: {e}"),
        }
    }
    Vec::new()
}

/// Folders searched for extensions, in priority order.
pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(d) = std::env::var("MEHFIL_EXTENSIONS") {
        dirs.extend(std::env::split_paths(&d));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("extensions"));
        }
    }
    if let Some(data) = data_dir() {
        dirs.push(data.join("extensions"));
    }
    // Development: games built by `cargo xtask dist` in the repository.
    #[cfg(debug_assertions)]
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../dist/extensions"));
    dirs
}

/// Where the user installs extra games (shown on the Get games page).
pub fn user_extensions_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("extensions"))
}

pub(crate) fn data_dir() -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    return None;
    #[cfg(target_os = "android")]
    return bevy::android::ANDROID_APP
        .get()
        .and_then(|app| app.internal_data_path())
        .map(|p| p.join("mehfil"));
    #[cfg(target_os = "ios")]
    return std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support/mehfil"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "ios",
        target_arch = "wasm32"
    )))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    #[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
    return base.map(|b| b.join("mehfil"));
}

/// Every valid extension found; the first copy of an id wins.
pub fn discover() -> (Vec<Extension>, Vec<String>) {
    let mut found: Vec<Extension> = Vec::new();
    let mut errors = Vec::new();
    for dir in search_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let hidden = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if hidden || !path.join("manifest.toml").exists() {
                continue;
            }
            match Extension::load(&path) {
                Ok(ext) if !found.iter().any(|e| e.id() == ext.id()) => found.push(ext),
                Ok(_) => {}
                Err(e) => errors.push(e),
            }
        }
    }
    // Installed copies (e.g. a newer version) take precedence over built-ins.
    for ext in builtin() {
        if !found.iter().any(|e| e.id() == ext.id()) {
            found.push(ext);
        }
    }
    (found, errors)
}
