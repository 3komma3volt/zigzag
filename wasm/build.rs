// The engine's version is ZigZag's own (the Cargo.toml above this one),
// so a release needs no second number bumped.
fn main() {
    let manifest = std::fs::read_to_string("../Cargo.toml").expect("ZigZag's Cargo.toml");
    let version = manifest
        .lines()
        .find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"'))
        .expect("ZigZag's version");
    println!("cargo:rustc-env=ZIGZAG_VERSION={version}");
    println!("cargo:rerun-if-changed=../Cargo.toml");
}
