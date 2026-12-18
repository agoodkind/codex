fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-ObjC");
        // [ag] Embed the fork's display name before signing the standalone executable.
        println!("cargo:rerun-if-changed=Info.plist");
        let plist = concat!(env!("CARGO_MANIFEST_DIR"), "/Info.plist");
        println!("cargo:rustc-link-arg-bin=codex=-Wl,-sectcreate,__TEXT,__info_plist,{plist}");
    }
}
