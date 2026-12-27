//! Reads and changes issues in task trackers with a plan and a confirmation.

mod call;
mod commands;
mod completion;
mod flags;
mod help;
mod keychain;
mod log;
mod login;
mod plans;
mod profiles;
mod settings;
#[cfg(test)]
mod tests;
mod trackers;
mod version;
mod work;

use std::sync::Arc;

fn main() {
    let app = work::App { keychain: Arc::new(keychain::System::here()), secret: Arc::new(login::read_secret) };
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    std::process::exit(call::run(&app, &docket_base::Ctx::of_program(), &args, call::Env::of_process()));
}
