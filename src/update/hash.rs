//! SHA-256 checksums, computed by the operating system's own tool.

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};

/// The checksums file published with each release, in `sha256sum` format.
pub const SUMS: &str = "SHA256SUMS";

/// The SHA-256 of `file` in lowercase hex.
pub fn sha256(file: &Path) -> Result<String> {
    let output = command(file)
        .output()
        .context("couldn't run the checksum tool")?;
    if !output.status.success() {
        bail!(
            "the checksum tool failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    parse(&String::from_utf8_lossy(&output.stdout))
        .context("couldn't read the checksum tool's output")
}

fn command(file: &Path) -> Command {
    if cfg!(windows) {
        let mut command = super::hidden("certutil");
        command.arg("-hashfile").arg(file).arg("SHA256");
        command
    } else if cfg!(target_os = "macos") {
        let mut command = Command::new("shasum");
        command.args(["-a", "256"]).arg(file);
        command
    } else {
        let mut command = Command::new("sha256sum");
        command.arg(file);
        command
    }
}

/// The hash in a tool's output: the first word of a line, or a whole line once its spaces
/// are removed (older certutil puts a space between bytes).
pub fn parse(output: &str) -> Option<String> {
    output
        .lines()
        .flat_map(|line| {
            let first = line.split_whitespace().next().unwrap_or_default();
            [first.to_string(), line.replace(' ', "")]
        })
        .find(|word| is_hash(word))
        .map(|word| word.to_lowercase())
}

/// The hash `sums` lists for the file `name`.
pub fn expected(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim().trim_start_matches('*');
        (file == name && is_hash(hash)).then(|| hash.to_lowercase())
    })
}

fn is_hash(word: &str) -> bool {
    word.len() == 64 && word.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    #[test]
    fn hashes_are_read_from_each_tools_output() {
        let certutil = format!(
            "SHA256 hash of a.zip:\r\n{HASH}\r\nCertUtil: -hashfile command completed successfully.\r\n"
        );
        assert_eq!(parse(&certutil).as_deref(), Some(HASH));
        let spaced: Vec<String> = HASH
            .as_bytes()
            .chunks(2)
            .map(|pair| String::from_utf8_lossy(pair).into_owned())
            .collect();
        let old_certutil = format!("SHA256 hash of a.zip:\n{}\n", spaced.join(" "));
        assert_eq!(parse(&old_certutil).as_deref(), Some(HASH));
        let sha256sum = format!("{}  /tmp/a.zip\n", HASH.to_uppercase());
        assert_eq!(parse(&sha256sum).as_deref(), Some(HASH));
        assert_eq!(parse("no hash here"), None);
    }

    #[test]
    fn the_sums_file_gives_each_archives_hash() {
        let other = "0".repeat(64);
        let sums = format!("{other}  goodagent-v1.0.0-x86_64-unknown-linux-gnu.tar.gz\n{HASH} *goodagent-v1.0.0-x86_64-pc-windows-msvc.zip\n");
        assert_eq!(
            expected(&sums, "goodagent-v1.0.0-x86_64-pc-windows-msvc.zip").as_deref(),
            Some(HASH)
        );
        assert_eq!(
            expected(&sums, "goodagent-v1.0.0-aarch64-apple-darwin.tar.gz"),
            None
        );
    }
}
