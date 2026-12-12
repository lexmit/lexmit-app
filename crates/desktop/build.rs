use std::{env, io, path::PathBuf, process::Command};

fn main() -> io::Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for path in [
        "scripts/catalogs.mts",
        "sidecar/package/dist/runtime.mjs",
        "locales",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
    }
    if !root.join("sidecar/package/dist/runtime.mjs").is_file() {
        return Err(io::Error::other(
            "Run sh sidecar/build.sh from the workspace first.",
        ));
    }
    let dest = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("catalogs.json");
    let status = Command::new("bun")
        .current_dir(&root)
        .arg("scripts/catalogs.mts")
        .arg(dest)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("Could not build the interface catalogs"));
    }
    Ok(())
}
