//! Build helper: `cargo xtask dist` compiles every extension to WebAssembly
//! and lays it out under `dist/extensions/<id>/`, where the platform finds it.

use std::path::{Path, PathBuf};
use std::process::{Command, exit};

fn main() {
    let task = std::env::args().nth(1).unwrap_or_default();
    match task.as_str() {
        "dist" | "ext" => dist(),
        _ => {
            eprintln!("usage: cargo xtask dist");
            exit(2);
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned()
}

fn dist() {
    let root = root();
    let cargo = wasm_cargo();
    for entry in std::fs::read_dir(root.join("extensions")).expect("extensions/") {
        let dir = entry.unwrap().path();
        let manifest = dir.join("manifest.toml");
        let cargo_toml = dir.join("Cargo.toml");
        if !manifest.exists() || !cargo_toml.exists() {
            continue;
        }
        let crate_name = field(&std::fs::read_to_string(&cargo_toml).unwrap(), "name");
        let manifest_text = std::fs::read_to_string(&manifest).unwrap();
        let id = field(&manifest_text, "id");
        let entry_name = field_opt(&manifest_text, "entry").unwrap_or_else(|| "game.wasm".into());

        let status = Command::new(&cargo)
            .current_dir(&root)
            .args([
                "build",
                "--release",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                &crate_name,
            ])
            .status()
            .expect("run cargo");
        if !status.success() {
            exit(1);
        }

        let wasm = root
            .join("target/wasm32-unknown-unknown/release")
            .join(format!("{}.wasm", crate_name.replace('-', "_")));
        let out = root.join("dist/extensions").join(&id);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::copy(&wasm, out.join(&entry_name)).unwrap();
        std::fs::copy(&manifest, out.join("manifest.toml")).unwrap();
        let assets = dir.join("assets");
        if assets.is_dir() {
            copy_dir(&assets, &out.join("assets"));
        }
        let size = std::fs::metadata(out.join(&entry_name)).unwrap().len();
        println!("packaged {id} -> {} ({} KiB)", out.display(), size / 1024);
    }
}

/// A cargo that can build for wasm32. The cargo running us may be a system
/// toolchain without that target (e.g. Arch's `rust` package), in which case
/// rustup's cargo is used: it honours `rust-toolchain.toml` and installs the
/// target listed there.
fn wasm_cargo() -> PathBuf {
    let current = PathBuf::from(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let has_wasm = Command::new(&rustc)
        .args([
            "--print",
            "target-libdir",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .is_some_and(|dir| std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some()));
    if has_wasm {
        return current;
    }
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")));
    if let Some(rustup_cargo) = home.map(|h| h.join("bin/cargo")) {
        if rustup_cargo.exists() && rustup_cargo != current {
            eprintln!(
                "xtask: {} has no wasm32 target, using rustup's {}",
                current.display(),
                rustup_cargo.display()
            );
            return rustup_cargo;
        }
    }
    eprintln!(
        "xtask: this Rust toolchain cannot build for wasm32-unknown-unknown.\n\
         Install rustup (https://rustup.rs), or on Arch: sudo pacman -S rust-wasm"
    );
    exit(1);
}

fn field_opt(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_owned())
    })
}

fn field(text: &str, key: &str) -> String {
    field_opt(text, key).unwrap_or_else(|| panic!("missing `{key}`"))
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        let dest = to.join(p.file_name().unwrap());
        if p.is_dir() {
            copy_dir(&p, &dest);
        } else {
            std::fs::copy(&p, &dest).unwrap();
        }
    }
}
