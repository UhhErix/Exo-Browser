//! Setup's icon, version information and manifest (it runs as the user, never elevated), and the
//! version as people read it.

fn main() {
    println!("cargo:rerun-if-changed=assets/exo-browser-setup.rc");
    println!("cargo:rerun-if-changed=assets/exo-browser-setup.manifest");
    println!("cargo:rerun-if-changed=../exo-browser/assets/exo-browser.ico");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let parts: Vec<u32> = version.split(['.', '-', '+']).take(3).map(|part| part.parse().unwrap_or(0)).collect();
    // 0.x is a beta: "Beta 0.1.0".
    let beta = parts.first() == Some(&0) && parts.iter().skip(1).any(|part| *part > 0);
    let label = if beta { format!("Beta {version}") } else { version.clone() };
    println!("cargo:rustc-env=EXO_LABEL={label}");
    println!("cargo:rerun-if-env-changed=EXO_BROWSER_SETUP_TEST_ROOT");
    if let Ok(root) = std::env::var("EXO_BROWSER_SETUP_TEST_ROOT") {
        println!("cargo:rustc-env=EXO_SETUP_TEST_ROOT={root}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut numbers = parts.clone();
    numbers.resize(3, 0);
    let comma = format!("{},{},{},0", numbers[0], numbers[1], numbers[2]);
    let product = if beta { format!("\"Exo Browser {label}\"") } else { "\"Exo Browser\"".to_string() };
    embed_resource::compile(
        "assets/exo-browser-setup.rc",
        [
            format!("EXO_VERSION_COMMA={comma}"),
            format!("EXO_VERSION_TEXT=\"{version}\""),
            format!("EXO_PRODUCT_NAME={product}"),
        ],
    )
    .manifest_optional()
    .expect("Setup's resources compile");
}
