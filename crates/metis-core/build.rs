//! `METIS_VERSION` for [`metis_core::VERSION`]: the `METIS_VERSION` env var
//! (set by the release workflow from the tag), else `git describe --tags`
//! (e.g. `0.1.4-2-g61c558e`), else the Cargo.toml version. Same rule as the
//! desktop's build.rs.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=METIS_VERSION");
    // A new commit or tag changes `git describe`.
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs/tags");
    println!("cargo:rerun-if-changed=../../.git/packed-refs");

    let version = version();
    println!("cargo:rustc-env=METIS_VERSION={version}");
}

fn version() -> String {
    let from_env = std::env::var("METIS_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let from_git = || {
        let out = Command::new("git")
            .args(["describe", "--tags", "--match", "v[0-9]*"])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let v = from_env
        .or_else(from_git)
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    v.trim().trim_start_matches('v').to_string()
}
