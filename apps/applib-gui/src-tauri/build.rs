fn main() {
    // Windows looks for the window's own DLL imports in System32 only, never next to the
    // exe, where a planted DLL would otherwise be loaded.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    tauri_build::build();
}
