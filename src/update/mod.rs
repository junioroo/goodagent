//! Updates from GitHub releases: checks for a newer version, then downloads the build for
//! this system, checks its SHA-256 and replaces the app.

mod hash;
mod install;
mod release;
mod version;

use std::process::Command;

pub use install::{install, remove_old, restart};
#[cfg(test)]
pub use release::Asset;
pub use release::{latest, Release};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// A command that opens no console window on Windows.
fn hidden(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}
