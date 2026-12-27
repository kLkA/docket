//! Notes the compiler and the commit for `docket version`.

use std::process::Command;

fn output(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().ok().filter(|o| o.status.success());
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

fn main() {
    println!("cargo::rerun-if-env-changed=DOCKET_BUILD_COMMIT");
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let version = output(&rustc, &["--version"]);
    println!("cargo::rustc-env=DOCKET_RUST={}", version.split(' ').nth(1).unwrap_or(""));
    let mut commit = std::env::var("DOCKET_BUILD_COMMIT").unwrap_or_default();
    // Only the repository of this package counts. A package from the registry can lie in a folder of another repository.
    if commit.is_empty() && std::path::Path::new("../../.git").exists() {
        let head = output("git", &["rev-parse", "--git-path", "logs/HEAD"]);
        println!("cargo::rerun-if-changed={head}");
        commit = output("git", &["rev-parse", "HEAD"]);
    }
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-env=DOCKET_COMMIT={commit}");
}
