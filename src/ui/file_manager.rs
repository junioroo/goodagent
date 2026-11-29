//! Showing files and folders in the system file manager (Explorer on Windows).

use std::path::Path;
use std::process::Command;

/// Opens the file manager with `path` selected.
pub fn reveal(path: &Path) {
    if cfg!(windows) {
        let _ = Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    } else {
        open_folder(path.parent().unwrap_or(path));
    }
}

/// Opens the file manager inside `dir`.
pub fn open_folder(dir: &Path) {
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = Command::new(opener).arg(dir).spawn();
}
