//! Build helper.
//!
//! * `cargo xtask dist`: compiles every extension to WebAssembly and lays it
//!   out under `dist/extensions/<id>/`, where the platform finds it.
//! * `cargo xtask apk`: builds a signed release APK (arm64) into `dist/`.
//! * `cargo xtask web`: builds the browser version into `dist/web/`.
//! * `cargo xtask ios`: (macOS only) builds an unsigned iOS app into
//!   `dist/mehfil-<version>-ios-unsigned.ipa`.

use std::path::{Path, PathBuf};
use std::process::{Command, exit};

fn main() {
    let task = std::env::args().nth(1).unwrap_or_default();
    match task.as_str() {
        "dist" | "ext" => dist(),
        "apk" => {
            dist();
            apk();
        }
        "web" => {
            dist();
            web();
        }
        "ios" => {
            dist();
            ios();
        }
        _ => {
            eprintln!("usage: cargo xtask dist|apk|web|ios");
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
    let cargo = cargo_for("wasm32-unknown-unknown");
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

/// A cargo that can build for `target`. The cargo running us may be a system
/// toolchain without that target (e.g. Arch's `rust` package), in which case
/// rustup's cargo is used: it honours `rust-toolchain.toml` and installs the
/// targets listed there.
fn cargo_for(target: &str) -> PathBuf {
    let current = PathBuf::from(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let has_target = Command::new(&rustc)
        .args(["--print", "target-libdir", "--target", target])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .is_some_and(|dir| std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some()));
    if has_target {
        return current;
    }
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")));
    if let Some(rustup_cargo) = home.map(|h| h.join("bin/cargo")) {
        if rustup_cargo.exists() && rustup_cargo != current {
            eprintln!(
                "xtask: {} has no {target} target, using rustup's {}",
                current.display(),
                rustup_cargo.display()
            );
            return rustup_cargo;
        }
    }
    eprintln!(
        "xtask: this Rust toolchain cannot build for {target}.\n\
         Install rustup (https://rustup.rs) and run `rustup target add {target}`."
    );
    exit(1);
}

// ------------------------------------------------------------------ android

const ANDROID_TARGET: &str = "aarch64-linux-android";
const ANDROID_ABI: &str = "arm64-v8a";
const MIN_SDK: u32 = 26;
const TARGET_SDK: u32 = 36;

fn run(cmd: &mut Command) {
    let shown = format!("{cmd:?}");
    let status = cmd.status().unwrap_or_else(|e| {
        eprintln!("xtask: cannot run {shown}: {e}");
        exit(1)
    });
    if !status.success() {
        eprintln!("xtask: failed: {shown}");
        exit(1);
    }
}

fn newest_subdir(dir: &Path) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v.pop()
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME"))
}

fn android_sdk() -> PathBuf {
    let sdk = std::env::var_os("ANDROID_HOME")
        .or_else(|| std::env::var_os("ANDROID_SDK_ROOT"))
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("Android/Sdk"));
    if !sdk.join("platforms").is_dir() {
        eprintln!(
            "xtask: Android SDK not found at {} (set ANDROID_HOME)",
            sdk.display()
        );
        exit(1);
    }
    sdk
}

fn host_tag() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin-x86_64"
    } else if cfg!(target_os = "windows") {
        "windows-x86_64"
    } else {
        "linux-x86_64"
    }
}

/// Release signing key: `MEHFIL_KEYSTORE` / `MEHFIL_KEYSTORE_PASS`, or a key
/// generated once in ~/.android. Keep it safe: Android only installs updates
/// signed with the same key.
fn keystore() -> (PathBuf, String) {
    if let (Some(ks), Some(pass)) = (
        std::env::var_os("MEHFIL_KEYSTORE"),
        std::env::var("MEHFIL_KEYSTORE_PASS").ok(),
    ) {
        return (PathBuf::from(ks), pass);
    }
    let dir = home().join(".android");
    let ks = dir.join("mehfil-release.jks");
    let pass_file = dir.join("mehfil-release.password");
    if ks.exists() && pass_file.exists() {
        return (
            ks,
            std::fs::read_to_string(&pass_file)
                .unwrap()
                .trim()
                .to_owned(),
        );
    }
    std::fs::create_dir_all(&dir).unwrap();
    let mut bytes = [0u8; 18];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut bytes)
        .unwrap();
    let pass: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    run(Command::new("keytool").args([
        "-genkeypair",
        "-keystore",
        ks.to_str().unwrap(),
        "-alias",
        "mehfil",
        "-keyalg",
        "RSA",
        "-keysize",
        "4096",
        "-validity",
        "10000",
        "-storepass",
        &pass,
        "-keypass",
        &pass,
        "-dname",
        "CN=Mehfil",
    ]));
    std::fs::write(&pass_file, &pass).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&pass_file, std::fs::Permissions::from_mode(0o600));
        let _ = std::fs::set_permissions(&ks, std::fs::Permissions::from_mode(0o600));
    }
    eprintln!("xtask: created release key {} (back it up!)", ks.display());
    (ks, pass)
}

fn apk() {
    let root = root();
    let sdk = android_sdk();
    let ndk = std::env::var_os("ANDROID_NDK_HOME")
        .map(PathBuf::from)
        .or_else(|| newest_subdir(&sdk.join("ndk")))
        .unwrap_or_else(|| {
            eprintln!("xtask: no NDK; install one with: sdkmanager --install 'ndk;29.0.14206865'");
            exit(1)
        });
    let build_tools = newest_subdir(&sdk.join("build-tools")).expect("no Android build-tools");
    let platform = newest_subdir(&sdk.join("platforms")).expect("no Android platform");
    let bin = ndk
        .join("toolchains/llvm/prebuilt")
        .join(host_tag())
        .join("bin");
    let clang = bin.join(format!("{ANDROID_TARGET}{MIN_SDK}-clang"));
    let env_target = ANDROID_TARGET.replace('-', "_");

    // 1. The native library.
    let cargo = cargo_for(ANDROID_TARGET);
    run(Command::new(&cargo)
        .current_dir(&root)
        .args([
            "build",
            "--release",
            "--target",
            ANDROID_TARGET,
            "-p",
            "mehfil-android",
        ])
        .env(
            format!("CARGO_TARGET_{}_LINKER", env_target.to_uppercase()),
            &clang,
        )
        .env(format!("CC_{env_target}"), &clang)
        .env(
            format!("CXX_{env_target}"),
            bin.join(format!("{ANDROID_TARGET}{MIN_SDK}-clang++")),
        )
        .env(format!("AR_{env_target}"), bin.join("llvm-ar"))
        .env("ANDROID_NDK_HOME", &ndk)
        .env("ANDROID_NDK_ROOT", &ndk));
    let so = root
        .join("target")
        .join(ANDROID_TARGET)
        .join("release/libmehfil_android.so");

    // 2. Resources, manifest and the library into an APK.
    let version = field(
        &std::fs::read_to_string(root.join("Cargo.toml")).unwrap(),
        "version",
    );
    let nums: Vec<u32> = version.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    let version_code = nums.first().unwrap_or(&0) * 10_000
        + nums.get(1).unwrap_or(&0) * 100
        + nums.get(2).unwrap_or(&0);
    let android = root.join("crates/mehfil-android");
    let work = root.join("target/apk");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(work.join(format!("lib/{ANDROID_ABI}"))).unwrap();
    std::fs::copy(
        &so,
        work.join(format!("lib/{ANDROID_ABI}/libmehfil_android.so")),
    )
    .unwrap();

    let aapt2 = build_tools.join("aapt2");
    run(Command::new(&aapt2)
        .args(["compile", "--dir"])
        .arg(android.join("res"))
        .arg("-o")
        .arg(work.join("res.zip")));
    let unsigned = work.join("unsigned.apk");
    run(Command::new(&aapt2)
        .arg("link")
        .arg("-o")
        .arg(&unsigned)
        .arg("--manifest")
        .arg(android.join("AndroidManifest.xml"))
        .arg("-I")
        .arg(platform.join("android.jar"))
        .args([
            "--min-sdk-version",
            &MIN_SDK.to_string(),
            "--target-sdk-version",
            &TARGET_SDK.to_string(),
        ])
        .args([
            "--version-code",
            &version_code.to_string(),
            "--version-name",
            &version,
        ])
        .arg(work.join("res.zip")));
    run(Command::new("zip")
        .current_dir(&work)
        .args(["-q", "-r"])
        .arg(&unsigned)
        .arg("lib"));

    // 3. Align and sign.
    let aligned = work.join("aligned.apk");
    run(Command::new(build_tools.join("zipalign"))
        .args(["-f", "-p", "4"])
        .arg(&unsigned)
        .arg(&aligned));
    let (ks, pass) = keystore();
    let out = root
        .join("dist")
        .join(format!("mehfil-{version}-{ANDROID_ABI}.apk"));
    run(Command::new(build_tools.join("apksigner"))
        .args(["sign", "--ks"])
        .arg(&ks)
        .args([
            "--ks-key-alias",
            "mehfil",
            "--ks-pass",
            &format!("pass:{pass}"),
            "--key-pass",
            &format!("pass:{pass}"),
        ])
        .arg("--out")
        .arg(&out)
        .arg(&aligned));
    run(Command::new(build_tools.join("apksigner"))
        .args(["verify"])
        .arg(&out));
    let size = std::fs::metadata(&out).unwrap().len();
    println!(
        "built {} ({:.1} MiB)",
        out.display(),
        size as f64 / (1024.0 * 1024.0)
    );
}

/// The web version: Mehfil compiled to WebAssembly with the shooter built in,
/// plus the JavaScript glue from wasm-bindgen and a page to host it.
fn web() {
    let root = root();
    let target = "wasm32-unknown-unknown";
    run(Command::new(cargo_for(target)).current_dir(&root).args([
        "build",
        "--profile",
        "web",
        "--target",
        target,
        "-p",
        "mehfil",
        "--features",
        "builtin",
    ]));

    // wasm-bindgen's CLI must match the library version exactly.
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).unwrap();
    let want = lock
        .split("[[package]]")
        .find(|p| p.contains("name = \"wasm-bindgen\"\n"))
        .map(|p| field(p, "version"))
        .expect("wasm-bindgen in Cargo.lock");
    let have = Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    if !have.ends_with(&want) {
        eprintln!(
            "xtask: need wasm-bindgen {want} (found '{have}'); install it with:\n  \
             cargo install wasm-bindgen-cli --version {want} --locked"
        );
        exit(1);
    }

    let out = root.join("dist/web");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    run(Command::new("wasm-bindgen")
        .args(["--target", "web", "--no-typescript", "--out-dir"])
        .arg(&out)
        .args(["--out-name", "mehfil"])
        .arg(root.join("target").join(target).join("web/mehfil.wasm")));
    std::fs::write(out.join("index.html"), WEB_PAGE).unwrap();
    let size = std::fs::metadata(out.join("mehfil_bg.wasm")).unwrap().len();
    println!(
        "built {} ({:.1} MiB of WebAssembly); serve the folder over HTTP to play",
        out.display(),
        size as f64 / 1048576.0
    );
}

/// An unsigned iOS app. It must be signed (Xcode with an Apple developer
/// account, or a sideloading tool) before an iPhone will run it.
fn ios() {
    let root = root();
    let target = "aarch64-apple-ios";
    if !cfg!(target_os = "macos") {
        eprintln!("xtask: iOS builds need macOS with Xcode");
        exit(1);
    }
    run(Command::new(cargo_for(target)).current_dir(&root).args([
        "build",
        "--release",
        "--target",
        target,
        "-p",
        "mehfil",
        "--features",
        "builtin",
    ]));
    let version = env!("CARGO_PKG_VERSION");
    let work = root.join("target/ios");
    let _ = std::fs::remove_dir_all(&work);
    let app = work.join("Payload/Mehfil.app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::copy(
        root.join("target").join(target).join("release/mehfil"),
        app.join("mehfil"),
    )
    .unwrap();
    std::fs::copy(
        root.join("crates/mehfil-android/res/mipmap-xxxhdpi/ic_launcher.png"),
        app.join("AppIcon.png"),
    )
    .unwrap();
    std::fs::write(
        app.join("Info.plist"),
        IOS_PLIST.replace("{VERSION}", version),
    )
    .unwrap();
    std::fs::write(app.join("PkgInfo"), "APPL????").unwrap();
    let ipa = root
        .join("dist")
        .join(format!("mehfil-{version}-ios-unsigned.ipa"));
    std::fs::create_dir_all(root.join("dist")).unwrap();
    let _ = std::fs::remove_file(&ipa);
    run(Command::new("zip")
        .current_dir(&work)
        .args(["-qr"])
        .arg(&ipa)
        .arg("Payload"));
    println!("built {}", ipa.display());
}

const IOS_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>abdulroufsidhu.mehfil</string>
  <key>CFBundleName</key><string>Mehfil</string>
  <key>CFBundleDisplayName</key><string>Mehfil</string>
  <key>CFBundleExecutable</key><string>mehfil</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{VERSION}</string>
  <key>CFBundleVersion</key><string>{VERSION}</string>
  <key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
  <key>CFBundleIconFiles</key><array><string>AppIcon.png</string></array>
  <key>MinimumOSVersion</key><string>15.0</string>
  <key>LSRequiresIPhoneOS</key><true/>
  <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
  <key>UIRequiredDeviceCapabilities</key><array><string>arm64</string></array>
  <key>UILaunchScreen</key><dict/>
  <key>UIRequiresFullScreen</key><true/>
  <key>UIStatusBarHidden</key><true/>
  <key>UISupportedInterfaceOrientations</key>
  <array>
    <string>UIInterfaceOrientationLandscapeLeft</string>
    <string>UIInterfaceOrientationLandscapeRight</string>
  </array>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Mehfil finds and connects to games on devices near you.</string>
</dict>
</plist>
"#;

const WEB_PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, user-scalable=no">
<title>Mehfil</title>
<style>
  html, body { margin: 0; height: 100%; background: #1b1e27; overflow: hidden; }
  canvas { display: block; width: 100%; height: 100%; outline: none; touch-action: none; }
  #loading { position: fixed; inset: 0; display: grid; place-items: center;
             color: #8a90a2; font: 16px system-ui, sans-serif; }
</style>
</head>
<body>
<div id="loading">Loading Mehfil…</div>
<canvas id="mehfil"></canvas>
<script type="module">
  import init from "./mehfil.js";
  init().catch((e) => {
    // Bevy hands control to the browser by throwing; that is not an error.
    if (!String(e).includes("Using exceptions for control flow")) throw e;
  }).finally(() => document.getElementById("loading").remove());
</script>
</body>
</html>
"#;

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
