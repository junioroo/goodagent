//! Downloads a release, checks it against the published checksums and puts it in place of the
//! running app. The old file is renamed first, since Windows can't overwrite a running exe.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::hash;
use super::release::{client, Release};

const BINARY: &str = if cfg!(windows) {
    "goodagent.exe"
} else {
    "goodagent"
};

/// Installs `release` over this app; it runs from the next start.
pub fn install(release: &Release) -> Result<()> {
    let dir = std::env::temp_dir().join(format!("goodagent-update-{}", release.version));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let archive = dir.join(&release.archive.name);
    download(&release.archive.url, &archive)?;
    let sums = client()?
        .get(&release.sums.url)
        .send()?
        .error_for_status()?
        .text()?;
    verify(&archive, &sums, &release.archive.name)?;
    let unpacked = dir.join("unpacked");
    fs::create_dir_all(&unpacked)?;
    extract(&archive, &unpacked)?;
    let binary = find_binary(&unpacked).context("the archive has no GoodAgent app")?;
    replace(&std::env::current_exe()?, &binary)?;
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

fn download(url: &str, to: &Path) -> Result<()> {
    let bytes = client()?.get(url).send()?.error_for_status()?.bytes()?;
    fs::File::create(to)?.write_all(&bytes)?;
    Ok(())
}

fn verify(file: &Path, sums: &str, name: &str) -> Result<()> {
    let wanted = hash::expected(sums, name)
        .with_context(|| format!("{} doesn't list {name}", hash::SUMS))?;
    if hash::sha256(file)? != wanted {
        bail!("the download doesn't match its checksum, so it wasn't installed");
    }
    Ok(())
}

/// Unpacks with the system's `tar`, which also reads zip files on Windows 10 and later.
fn extract(archive: &Path, into: &Path) -> Result<()> {
    let mut command = if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        super::hidden(&format!(r"{root}\System32\tar.exe"))
    } else {
        std::process::Command::new("tar")
    };
    let output = command
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .output()?;
    if !output.status.success() {
        bail!(
            "couldn't unpack the update: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// The app in the unpacked folder or one folder down.
fn find_binary(folder: &Path) -> Option<PathBuf> {
    let direct = folder.join(BINARY);
    if direct.is_file() {
        return Some(direct);
    }
    fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path().join(BINARY)))
        .find(|path| path.is_file())
}

/// Moves `current` aside and copies `new` in its place; puts it back if the copy fails.
fn replace(current: &Path, new: &Path) -> Result<()> {
    let old = old_path(current);
    let _ = fs::remove_file(&old);
    fs::rename(current, &old).context("couldn't move the running app aside")?;
    if let Err(err) = fs::copy(new, current) {
        let _ = fs::rename(&old, current);
        return Err(err).context("couldn't copy the new version in");
    }
    make_runnable(current)
}

#[cfg(unix)]
fn make_runnable(file: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(file, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_runnable(_file: &Path) -> Result<()> {
    Ok(())
}

fn old_path(current: &Path) -> PathBuf {
    current.with_extension("old")
}

/// Deletes the previous version left by an update.
pub fn remove_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(old_path(&exe));
    }
}

/// Starts the app again, from the new version.
pub fn restart() -> Result<()> {
    std::process::Command::new(std::env::current_exe()?).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("goodagent_update_{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("goodagent-v1-x")).unwrap();
        root
    }

    #[test]
    fn the_new_version_replaces_the_app_and_the_old_one_is_kept_aside() {
        let root = folder("replace");
        let current = root.join(BINARY);
        fs::write(&current, "old").unwrap();
        let new = root.join("goodagent-v1-x").join(BINARY);
        fs::write(&new, "new").unwrap();
        assert_eq!(find_binary(&root.join("missing")), None);
        assert_eq!(find_binary(&root).unwrap(), current, "a direct file wins");
        fs::remove_file(&current).unwrap();
        assert_eq!(find_binary(&root).unwrap(), new, "one folder down");
        fs::write(&current, "old").unwrap();
        replace(&current, &new).unwrap();
        assert_eq!(fs::read_to_string(&current).unwrap(), "new");
        assert_eq!(fs::read_to_string(old_path(&current)).unwrap(), "old");
    }

    #[test]
    fn a_failed_copy_puts_the_app_back() {
        let root = folder("restore");
        let current = root.join(BINARY);
        fs::write(&current, "old").unwrap();
        assert!(replace(&current, &root.join("nothing")).is_err());
        assert_eq!(fs::read_to_string(&current).unwrap(), "old");
    }

    #[test]
    fn a_wrong_checksum_is_refused() {
        let root = folder("verify");
        let file = root.join("a.zip");
        fs::write(&file, "test").unwrap();
        let wrong = format!("{}  a.zip\n", "0".repeat(64));
        assert!(verify(&file, &wrong, "a.zip").is_err());
        assert!(verify(&file, &wrong, "b.zip").is_err(), "not listed");
        let right = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08  a.zip";
        verify(&file, right, "a.zip").unwrap();
    }
}
