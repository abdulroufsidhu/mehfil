//! High scores, kept by the platform for every game that reports results.
//!
//! One table per game, mode and mode setting (300 zombies is a different
//! contest from 4000). Saved as TOML in the app's data folder, or in the
//! browser's local storage on the web.

use serde::{Deserialize, Serialize};

/// Entries kept per table.
pub const KEEP: usize = 10;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub score: u32,
    /// The game's second number, such as the wave reached.
    pub stat: u32,
    pub name: String,
    /// Unix seconds.
    pub when: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Table {
    game: String,
    mode: u32,
    param: u32,
    entries: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Scores {
    #[serde(default)]
    tables: Vec<Table>,
}

impl Scores {
    pub fn load() -> Self {
        storage::read()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        match toml::to_string(self) {
            Ok(text) => storage::write(&text),
            Err(e) => eprintln!("mehfil: could not save high scores: {e}"),
        }
    }

    /// Best first.
    pub fn top(&self, game: &str, mode: u32, param: u32) -> &[Entry] {
        self.tables
            .iter()
            .find(|t| t.game == game && t.mode == mode && t.param == param)
            .map(|t| t.entries.as_slice())
            .unwrap_or(&[])
    }

    /// Adds a result and saves. Returns its place in the table (0 is the
    /// new best), or `None` if it did not make the table.
    pub fn record(&mut self, game: &str, mode: u32, param: u32, entry: Entry) -> Option<usize> {
        let rank = self.insert(game, mode, param, entry);
        if rank.is_some() {
            self.save();
        }
        rank
    }

    fn insert(&mut self, game: &str, mode: u32, param: u32, entry: Entry) -> Option<usize> {
        if entry.score == 0 {
            return None;
        }
        let i = match self
            .tables
            .iter()
            .position(|t| t.game == game && t.mode == mode && t.param == param)
        {
            Some(i) => i,
            None => {
                self.tables.push(Table {
                    game: game.to_owned(),
                    mode,
                    param,
                    entries: Vec::new(),
                });
                self.tables.len() - 1
            }
        };
        let entries = &mut self.tables[i].entries;
        // Ties go below the older entry: the first to reach a score keeps it.
        let rank = entries.partition_point(|e| e.score >= entry.score);
        if rank >= KEEP {
            return None;
        }
        entries.insert(rank, entry);
        entries.truncate(KEEP);
        Some(rank)
    }
}

pub fn now() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(not(target_arch = "wasm32"))]
mod storage {
    use std::path::PathBuf;

    fn path() -> Option<PathBuf> {
        crate::extension::data_dir().map(|d| d.join("scores.toml"))
    }

    pub fn read() -> Option<String> {
        std::fs::read_to_string(path()?).ok()
    }

    pub fn write(text: &str) {
        let Some(path) = path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Write then rename, so a crash mid-save never loses the table.
        let tmp = path.with_extension("toml.part");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)) {
            eprintln!("mehfil: could not save high scores: {e}");
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod storage {
    const KEY: &str = "mehfil.scores";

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

    fn e(score: u32, name: &str) -> Entry {
        Entry {
            score,
            stat: 1,
            name: name.into(),
            when: 0,
        }
    }

    #[test]
    fn ranks_and_keeps_the_best() {
        let mut s = Scores::default();
        assert_eq!(s.insert("g", 0, 300, e(50, "a")), Some(0));
        assert_eq!(s.insert("g", 0, 300, e(80, "b")), Some(0));
        // A tie ranks below the score already there.
        assert_eq!(s.insert("g", 0, 300, e(50, "c")), Some(2));
        assert_eq!(s.insert("g", 0, 300, e(0, "zero")), None);
        // Other settings are other tables.
        assert_eq!(s.insert("g", 0, 1000, e(10, "d")), Some(0));
        let names: Vec<_> = s.top("g", 0, 300).iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["b", "a", "c"]);
        for i in 0..20 {
            s.insert("g", 0, 300, e(100 + i, "x"));
        }
        assert_eq!(s.top("g", 0, 300).len(), KEEP);
        assert_eq!(s.insert("g", 0, 300, e(1, "low")), None);
        // Survives a save and load.
        let text = toml::to_string(&s).unwrap();
        let back: Scores = toml::from_str(&text).unwrap();
        assert_eq!(back.top("g", 0, 300), s.top("g", 0, 300));
    }
}
