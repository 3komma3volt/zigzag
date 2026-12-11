fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows/AppIcon.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=src/machine/profiles.json");

    builtin_hoops();

    // On Windows every ZigZag .exe gets its icon and version metadata from a
    // resource compiled in by winresource. Elsewhere this file is a no-op.
    #[cfg(windows)]
    {
        let icon = std::path::Path::new("packaging/windows/AppIcon.ico");
        if !icon.exists() {
            println!(
                "cargo:warning=packaging/windows/AppIcon.ico is missing; \
                 run packaging/windows/make-icon.sh to regenerate it."
            );
            return;
        }
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon.to_str().unwrap());
        res.set("ProductName", "ZigZag");
        res.set("FileDescription", "ZigZag embroidery studio");
        res.set("CompanyName", "ZigZag");
        res.set("LegalCopyright", "Apache-2.0 licensed. See NOTICE.");
        res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        res.set("FileVersion", env!("CARGO_PKG_VERSION"));
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource compile failed: {e}");
        }
    }
}

/// The built-in machines' names and hoops (mm), out of
/// `src/machine/profiles.json`, as a table compiled in
/// (`machine::profile::builtin_hoops`): what the file checker needs of
/// them, without the whole file and a JSON reader in the WebAssembly
/// engine. By `Profile::from_json`'s rules; a test there holds the two
/// together.
fn builtin_hoops() {
    use std::fmt::Write as _;
    let text = std::fs::read_to_string("src/machine/profiles.json").expect("reading src/machine/profiles.json");
    let v: serde_json::Value = serde_json::from_str(&text).expect("src/machine/profiles.json isn't JSON");
    let hoop = |h: &str| -> Option<(f64, f64)> {
        let (w, t) = h.split_once(['x', 'X', '×'])?;
        let (w, t) = (w.trim().parse::<f64>().ok()?, t.trim().parse::<f64>().ok()?);
        (w > 0.0 && t > 0.0).then_some((w, t))
    };
    let mut ids: Vec<&str> = Vec::new();
    let mut out = String::from("pub const BUILTIN_HOOPS: &[(&str, &[(f64, f64)])] = &[\n");
    for m in v["machines"].as_array().expect("profiles.json has no \"machines\" list") {
        let (Some(id), Some(name)) = (m["id"].as_str(), m["name"].as_str().map(str::trim)) else {
            continue;
        };
        let mut hoops: Vec<(f64, f64)> = Vec::new();
        for h in m["hoops"].as_array().into_iter().flatten().filter_map(|h| h.as_str()).filter_map(hoop) {
            if !hoops.iter().any(|k| (k.0 - h.0).abs() < 0.005 && (k.1 - h.1).abs() < 0.005) {
                hoops.push(h);
            }
        }
        if name.is_empty() || hoops.is_empty() || ids.contains(&id) {
            continue;
        }
        ids.push(id);
        write!(out, "    ({name:?}, &[").unwrap();
        for (w, t) in hoops {
            write!(out, "({w:?}, {t:?}), ").unwrap();
        }
        out.push_str("]),\n");
    }
    out.push_str("];\n");
    let dest = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("builtin_hoops.rs");
    std::fs::write(dest, out).expect("writing builtin_hoops.rs");
}
