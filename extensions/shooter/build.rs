fn main() {
    // Games keep almost nothing on the stack; a small stack keeps memory (and
    // therefore rollback snapshots) small. Only for the game module itself,
    // not for other WebAssembly builds such as the web version of Mehfil.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size=65536");
    }
}
