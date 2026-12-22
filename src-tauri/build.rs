use std::{env, fs, path::PathBuf};

fn main() {
    bundle_navigator_bridge();
    tauri_build::build();
}

/// Embeds the Navigator Bridge companion plugin (M2-09) so the manager can install it into a
/// profile. Building it needs a local game install (scripts/build-navigator-bridge.ps1), so a
/// manager built without it still works and reports the bridge as unavailable.
fn bundle_navigator_bridge() {
    const DEFAULT: &str =
        "../game-plugin/NavigatorBridge/bin/Release/netstandard2.1/LCMM.NavigatorBridge.dll";
    println!("cargo:rerun-if-env-changed=LCMM_NAVIGATOR_BRIDGE_DLL");
    let source = env::var_os("LCMM_NAVIGATOR_BRIDGE_DLL")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT));
    println!("cargo:rerun-if-changed={}", source.display());
    let bytes = fs::read(&source).unwrap_or_default();
    if bytes.is_empty() {
        println!(
            "cargo:warning=Navigator Bridge DLL not found; this build cannot install it into profiles. Run scripts/build-navigator-bridge.ps1 first."
        );
    }
    let output =
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("navigator-bridge.dll");
    // Rewriting identical bytes would change the timestamp and rebuild the app every time.
    if fs::read(&output).ok().as_deref() != Some(bytes.as_slice()) {
        fs::write(&output, &bytes).expect("write the bundled Navigator Bridge");
    }
}
