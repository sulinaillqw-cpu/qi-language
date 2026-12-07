fn main() {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = std::process::Command::new(rustc)
        .arg("--version")
        .output()
        .expect("query actual Rust compiler version");
    assert!(
        output.status.success(),
        "Rust compiler version query failed"
    );
    let version = String::from_utf8(output.stdout).expect("UTF-8 Rust version");
    println!("cargo:rustc-env=PILOT_RUSTC_VERSION={}", version.trim());
    println!("cargo:rerun-if-changed=build.rs");
}
