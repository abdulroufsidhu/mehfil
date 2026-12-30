//! Getting games: the online catalog, downloads and installs.
//!
//! The catalog is a `catalog.toml` on the web (by default the repository's
//! `extensions` branch on GitHub, which CI publishes on every merge). Each
//! game's files sit next to it as `<id>/<file>`, listed in the catalog with
//! their SHA-256, so a download that was cut short or altered is rejected.
//!
//! Installed games go to [`crate::extension::user_extensions_dir`]. In the
//! browser there is no such folder: installed games live in memory for the
//! visit (the browser's HTTP cache makes the next download quick).

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::extension::Extension;

/// The published catalog. `MEHFIL_CATALOG` overrides it, at run or build time.
pub const CATALOG_URL: &str =
    "https://raw.githubusercontent.com/abdulroufsidhu/mehfil/extensions/catalog.toml";

#[derive(Deserialize, Clone, Debug)]
pub struct Catalog {
    pub format: u32,
    #[serde(default)]
    pub games: Vec<Entry>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub abi: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub min_players: u8,
    #[serde(default)]
    pub max_players: u8,
    pub files: Vec<File>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct File {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

impl Entry {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    pub fn players(&self) -> String {
        match (self.min_players, self.max_players) {
            (_, 0 | 1) => "Single player".into(),
            (a, b) if a == b => format!("{b} players"),
            (a, b) => format!("{}–{b} players", a.max(1)),
        }
    }
}

#[derive(Clone, Debug)]
pub enum CatalogState {
    Loading,
    Ready(Vec<Entry>),
    Failed(String),
}

/// What the store page shows for one game.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    NotInstalled,
    Installing {
        done: usize,
        total: usize,
    },
    Installed,
    UpdateAvailable,
    /// Needs a newer (or older) Mehfil.
    Incompatible,
    Failed(String),
}

enum Msg {
    Catalog(Result<Catalog, String>),
    File {
        id: String,
        version: String,
        path: String,
        data: Result<Vec<u8>, String>,
    },
}

struct Download {
    entry: Entry,
    files: HashMap<String, Vec<u8>>,
}

pub struct Store {
    pub catalog: CatalogState,
    url: String,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    downloads: HashMap<String, Download>,
    failed: HashMap<String, String>,
}

impl Store {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        // Set when running, or when building (the browser has no environment).
        let url = std::env::var("MEHFIL_CATALOG")
            .ok()
            .or(option_env!("MEHFIL_CATALOG").map(str::to_owned))
            .unwrap_or_else(|| CATALOG_URL.to_owned());
        let mut s = Self {
            catalog: CatalogState::Loading,
            url,
            tx,
            rx,
            downloads: HashMap::new(),
            failed: HashMap::new(),
        };
        s.refresh();
        s
    }

    /// (Re)loads the catalog.
    pub fn refresh(&mut self) {
        self.catalog = CatalogState::Loading;
        let tx = self.tx.clone();
        // Ask caches in between for a fresh copy.
        let url = format!("{}?t={}", self.url, now_secs() / 60);
        ehttp::fetch(ehttp::Request::get(url), move |r| {
            let parsed = ok_bytes(r).and_then(|b| {
                let text = String::from_utf8(b).map_err(|_| "catalog is not text".to_owned())?;
                toml::from_str::<Catalog>(&text).map_err(|e| format!("bad catalog: {e}"))
            });
            let _ = tx.send(Msg::Catalog(parsed));
        });
    }

    pub fn status(&self, entry: &Entry, installed: Option<&Extension>) -> Status {
        if let Some(d) = self.downloads.get(&entry.id) {
            return Status::Installing {
                done: d.files.len(),
                total: d.entry.files.len(),
            };
        }
        if let Some(e) = self.failed.get(&entry.id) {
            return Status::Failed(e.clone());
        }
        let compatible = entry.abi == mehfil_abi::ABI_VERSION;
        match installed {
            Some(ext) if newer(&entry.version, &ext.manifest.game.version) && compatible => {
                Status::UpdateAvailable
            }
            Some(_) => Status::Installed,
            None if !compatible => Status::Incompatible,
            None => Status::NotInstalled,
        }
    }

    pub fn busy(&self) -> bool {
        !self.downloads.is_empty()
    }

    /// Starts downloading every file of `entry`.
    pub fn install(&mut self, entry: &Entry) {
        if self.downloads.contains_key(&entry.id) {
            return;
        }
        self.failed.remove(&entry.id);
        let base = self.url.rsplit_once('/').map(|(b, _)| b).unwrap_or("");
        for f in &entry.files {
            let tx = self.tx.clone();
            let (id, version, path) = (entry.id.clone(), entry.version.clone(), f.path.clone());
            let url = format!("{base}/{}/{}?v={}", entry.id, f.path, entry.version);
            ehttp::fetch(ehttp::Request::get(url), move |r| {
                let _ = tx.send(Msg::File {
                    id,
                    version,
                    path,
                    data: ok_bytes(r),
                });
            });
        }
        self.downloads.insert(
            entry.id.clone(),
            Download {
                entry: entry.clone(),
                files: HashMap::new(),
            },
        );
    }

    /// Handles finished requests. Returns games that finished installing.
    pub fn poll(&mut self) -> Vec<Result<Extension, String>> {
        let mut done = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Catalog(r) => {
                    self.catalog = match r {
                        Ok(c) if c.format == 1 => CatalogState::Ready(c.games),
                        Ok(c) => CatalogState::Failed(format!(
                            "the catalog is format {}; update Mehfil to read it",
                            c.format
                        )),
                        Err(e) => CatalogState::Failed(e),
                    };
                }
                Msg::File {
                    id,
                    version,
                    path,
                    data,
                } => {
                    let Some(d) = self.downloads.get_mut(&id) else {
                        continue;
                    };
                    if d.entry.version != version {
                        continue;
                    }
                    let checked = data.and_then(|bytes| {
                        let want = d
                            .entry
                            .files
                            .iter()
                            .find(|f| f.path == path)
                            .map(|f| &f.sha256);
                        let got = hex(&Sha256::digest(&bytes));
                        if want.is_some_and(|w| w.eq_ignore_ascii_case(&got)) {
                            Ok(bytes)
                        } else {
                            Err(format!("{path} did not download correctly"))
                        }
                    });
                    match checked {
                        Ok(bytes) => {
                            d.files.insert(path, bytes);
                            if d.files.len() == d.entry.files.len() {
                                let d = self.downloads.remove(&id).expect("present");
                                let r = finish(&d);
                                if let Err(e) = &r {
                                    self.failed.insert(id, e.clone());
                                }
                                done.push(r);
                            }
                        }
                        Err(e) => {
                            self.downloads.remove(&id);
                            self.failed.insert(id, e.clone());
                            done.push(Err(e));
                        }
                    }
                }
            }
        }
        done
    }
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

/// Writes a complete download into place (or, in the browser, keeps it in
/// memory) and loads it.
fn finish(d: &Download) -> Result<Extension, String> {
    let id = &d.entry.id;
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        || id.starts_with('.')
    {
        return Err(format!("unsafe game id {id:?}"));
    }
    for path in d.files.keys() {
        if path.is_empty()
            || path.starts_with('/')
            || path.contains('\\')
            || path.split('/').any(|c| c == ".." || c.is_empty())
        {
            return Err(format!("unsafe file path {path:?}"));
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let manifest = d
            .files
            .get("manifest.toml")
            .ok_or("the download has no manifest.toml")?;
        let manifest = std::str::from_utf8(manifest).map_err(|_| "manifest is not text")?;
        Extension::in_memory(manifest, d.files.clone())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let root =
            crate::extension::user_extensions_dir().ok_or("no folder to install games into")?;
        let tmp = root.join(format!(".{id}.part"));
        let dest = root.join(id);
        let write = || -> std::io::Result<()> {
            let _ = std::fs::remove_dir_all(&tmp);
            for (path, bytes) in &d.files {
                let p = tmp.join(path);
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(p, bytes)?;
            }
            let _ = std::fs::remove_dir_all(&dest);
            std::fs::rename(&tmp, &dest)
        };
        write().map_err(|e| format!("could not save {}: {e}", d.entry.name))?;
        Extension::load(&dest)
    }
}

/// Removes an installed game. Games that came with Mehfil can't be removed.
pub fn uninstall(ext: &Extension) -> Result<(), String> {
    match &ext.source {
        crate::extension::Source::Dir(dir) => {
            let root = crate::extension::user_extensions_dir();
            if root.as_ref().is_some_and(|r| dir.starts_with(r)) {
                std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
            } else {
                Err("this game wasn't installed from the store".into())
            }
        }
        crate::extension::Source::Memory { .. } => Ok(()),
        crate::extension::Source::Embedded { .. } => Err("this game came with Mehfil".into()),
    }
}

fn ok_bytes(r: Result<ehttp::Response, String>) -> Result<Vec<u8>, String> {
    match r {
        Ok(r) if r.ok => Ok(r.bytes),
        Ok(r) => Err(format!(
            "the server answered {} {}",
            r.status, r.status_text
        )),
        Err(e) => Err(friendly_error(&e)),
    }
}

fn friendly_error(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("dns")
        || l.contains("resolve")
        || l.contains("connect")
        || l.contains("network")
        || l.contains("fetch")
    {
        "no internet connection".into()
    } else {
        e.to_owned()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn now_secs() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// True if version `a` is newer than `b` ("0.10.0" > "0.9.3").
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.split(['.', '-', '+'])
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    parse(a) > parse(b)
}

/// "24 KB", "1.3 MB".
pub fn human_size(bytes: u64) -> String {
    if bytes < 1_000_000 {
        format!("{} KB", bytes.div_ceil(1000).max(1))
    } else {
        format!("{:.1} MB", bytes as f64 / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(newer("0.10.0", "0.9.3"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn catalog_parses() {
        let c: Catalog = toml::from_str(
            r#"
format = 1
[[games]]
id = "mehfil.shooter"
name = "Shooter"
version = "0.1.0"
abi = 1
min_players = 1
max_players = 8
[[games.files]]
path = "manifest.toml"
sha256 = "00"
size = 1000
[[games.files]]
path = "game.wasm"
sha256 = "11"
size = 24000
"#,
        )
        .unwrap();
        assert_eq!(c.games[0].size(), 25000);
        assert_eq!(c.games[0].players(), "1–8 players");
        assert_eq!(human_size(25000), "25 KB");
    }

    /// Serves `files` over HTTP on a free local port; returns the base URL.
    fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let path = path.split('?').next().unwrap_or("").trim_start_matches('/');
                let body = files
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, b)| b.clone());
                let (status, body) = match body {
                    Some(b) => ("200 OK", b),
                    None => ("404 Not Found", Vec::new()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });
        base
    }

    fn wait(
        store: &mut Store,
        mut done: impl FnMut(&Store) -> bool,
    ) -> Vec<Result<Extension, String>> {
        let mut out = Vec::new();
        for _ in 0..500 {
            out.extend(store.poll());
            if done(store) {
                return out;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("timed out");
    }

    #[test]
    fn installs_and_rejects_tampered_files() {
        let manifest = format!(
            "[game]\nid = \"test.game\"\nname = \"Test\"\nversion = \"1.0.0\"\nabi = {}\n",
            mehfil_abi::ABI_VERSION
        );
        let wasm = b"\0asm-not-really".to_vec();
        let sha = |b: &[u8]| hex(&Sha256::digest(b));
        let catalog = |id: &str, wasm_sha: &str| {
            format!(
                "format = 1\n[[games]]\nid = \"{id}\"\nname = \"Test\"\nversion = \"1.0.0\"\nabi = {}\n\
                 [[games.files]]\npath = \"manifest.toml\"\nsha256 = \"{}\"\nsize = 1\n\
                 [[games.files]]\npath = \"game.wasm\"\nsha256 = \"{wasm_sha}\"\nsize = 1\n",
                mehfil_abi::ABI_VERSION,
                sha(manifest.as_bytes())
            )
        };
        let tmp = std::env::temp_dir().join(format!("mehfil-store-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        // SAFETY: this is the only test that touches these variables.
        unsafe { std::env::set_var("XDG_DATA_HOME", &tmp) };

        for (good, wasm_sha) in [(true, sha(&wasm)), (false, "0".repeat(64))] {
            let base = serve(vec![
                (
                    "catalog.toml".into(),
                    catalog("test.game", &wasm_sha).into_bytes(),
                ),
                (
                    "test.game/manifest.toml".into(),
                    manifest.clone().into_bytes(),
                ),
                ("test.game/game.wasm".into(), wasm.clone()),
            ]);
            unsafe { std::env::set_var("MEHFIL_CATALOG", format!("{base}/catalog.toml")) };
            let mut store = Store::new();
            wait(&mut store, |s| !matches!(s.catalog, CatalogState::Loading));
            let CatalogState::Ready(games) = store.catalog.clone() else {
                panic!("catalog: {:?}", store.catalog)
            };
            store.install(&games[0]);
            let results = wait(&mut store, |s| !s.busy());
            assert_eq!(results.len(), 1);
            let dest = crate::extension::user_extensions_dir()
                .unwrap()
                .join("test.game");
            if good {
                let ext = results.into_iter().next().unwrap().expect("installed");
                assert_eq!(ext.wasm().unwrap(), wasm);
                assert!(dest.join("manifest.toml").exists());
                assert_eq!(store.status(&games[0], Some(&ext)), Status::Installed);
                uninstall(&ext).unwrap();
                assert!(!dest.exists());
            } else {
                assert!(results[0].is_err(), "tampered file accepted");
                assert!(!dest.exists());
                assert!(matches!(store.status(&games[0], None), Status::Failed(_)));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
