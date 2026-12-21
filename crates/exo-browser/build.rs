//! Gives the executable its icon and version information (Explorer, the taskbar, Alt+Tab).

fn main() {
    println!("cargo:rerun-if-changed=assets/exo-browser.rc");
    println!("cargo:rerun-if-changed=assets/exo-browser.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let mut parts: Vec<&str> = version.split(['.', '-']).take(3).collect();
    parts.resize(3, "0");
    let comma = format!("{},{},{},0", parts[0], parts[1], parts[2]);
    let text = format!("\"{version}\"");
    embed_resource::compile("assets/exo-browser.rc", [format!("EXO_VERSION_COMMA={comma}"), format!("EXO_VERSION_TEXT={text}")])
        .manifest_optional()
        .expect("the icon resource compiles");
}
