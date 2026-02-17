use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use color_eyre::eyre::{bail, Context, Result};

fn main() -> Result<()> {
    color_eyre::install()?;

    let workspace_root = find_workspace_root()?;

    // build embedded firmware
    {
        let mut cmd = Command::new("cargo");
        cmd.current_dir(&workspace_root).args([
            "build",
            "-p",
            "embedded-assignment-embedded",
            "--target=thumbv7m-none-eabi",
        ]);
        run(cmd, "building embedded firmware")?;
    }

    // build the host runner in release mode
    {
        let mut cmd = Command::new("cargo");
        cmd.current_dir(&workspace_root)
            .args(["build", "-p", "embedded-assignment-runner", "--release"]);
        run(cmd, "building host runner (release)")?;
    }

    // run the runner, pointing at the built firmware ELF
    let firmware_elf = workspace_root
        .join("target")
        .join("thumbv7m-none-eabi")
        .join("debug")
        .join("embedded-assignment-embedded");

    if !firmware_elf.exists() {
        bail!(
            "Expected firmware ELF at {:?}, but it does not exist.\n\
             The embedded build may have failed or produced a differently named artifact.",
            firmware_elf
        );
    }

    {
        let mut cmd = Command::new("cargo");
        cmd.current_dir(&workspace_root).args([
            "run",
            "-p",
            "embedded-assignment-runner",
            "--release",
            "--",
            firmware_elf
                .to_str()
                .expect("firmware path must be valid UTF-8"),
        ]);
        run(cmd, "running host runner")?;
    }

    Ok(())
}

fn run(mut cmd: Command, what: &str) -> Result<ExitStatus> {
    eprintln!("[builder] {what}...");
    let status = cmd
        .status()
        .with_context(|| format!("failed to spawn command for {what}"))?;
    if !status.success() {
        bail!("command failed while {what} (exit: {status})");
    }
    Ok(status)
}

fn find_workspace_root() -> Result<PathBuf> {
    let mut dir = std::env::current_dir().context("could not read current dir")?;

    loop {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file() {
            let contents = std::fs::read_to_string(&manifest)
                .with_context(|| format!("failed reading {:?}", manifest))?;
            if contents.contains("[workspace]") {
                return Ok(dir);
            }
        }

        if !dir.pop() {
            break;
        }
    }

    bail!("Could not locate workspace root (Cargo.toml with [workspace])")
}

#[allow(dead_code)]
fn _is_in(dir: &Path, child: &Path) -> bool {
    child.starts_with(dir)
}
