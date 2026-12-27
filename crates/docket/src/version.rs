//! Says which build of the program runs.

use docket_base::json::{record, some, Value};

pub struct Version {
    commit: &'static str,
    rust: &'static str,
}

/// The build of this program. The build script gives the commit and the compiler.
pub const THIS: Version = Version { commit: env!("DOCKET_COMMIT"), rust: env!("DOCKET_RUST") };

/// The names of the system that people know from other tools.
fn system() -> (&'static str, &'static str) {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        arch => arch,
    };
    (os, arch)
}

impl Version {
    pub fn to_json(&self) -> Value {
        let (os, arch) = system();
        let version = format!("v{}", docket_core::VERSION);
        record([("version", Some(version.into())), ("commit", some(self.commit)), ("rust", Some(self.rust.into())), ("os", Some(os.into())), ("arch", Some(arch.into()))])
    }

    /// One line, such as `docket v0.0.1, commit 9d17213, rust1.86.0, darwin/arm64`.
    pub fn text(&self) -> String {
        let (os, arch) = system();
        let commit = if self.commit.is_empty() { String::new() } else { format!("commit {:.7}, ", self.commit) };
        format!("docket v{}, {commit}rust{}, {os}/{arch}\n", docket_core::VERSION, self.rust)
    }
}
