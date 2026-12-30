//! The product name and version in the file's properties, which code signing checks.

fn main() {
    println!("cargo:rerun-if-changed=applib.rc");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let part = |name: &str| std::env::var(name).expect("package version");
    embed_resource::compile(
        "applib.rc",
        [
            format!(
                "VERSION_NUMBERS={},{},{},0",
                part("CARGO_PKG_VERSION_MAJOR"),
                part("CARGO_PKG_VERSION_MINOR"),
                part("CARGO_PKG_VERSION_PATCH")
            ),
            format!("VERSION_TEXT=\"{}\"", part("CARGO_PKG_VERSION")),
        ],
    )
    .manifest_required()
    .expect("applib.rc");
}
