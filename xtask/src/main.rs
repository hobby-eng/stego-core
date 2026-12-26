//! The repository's own tasks. `cargo xtask api` writes docs/API.md from the code: every public
//! item of the library, from its rustdoc, and every command of `stego-lab`, from its help.
//! `cargo xtask api --check` fails when the file differs from what the code gives.
//! `cargo xtask locks` fails when the lock files of the library, the browser checks and the fuzz
//! targets take different versions of one crate.

mod api;
mod locks;
mod source;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The nightly whose rustdoc writes the JSON, pinned so that its format does not change.
const NIGHTLY: &str = "nightly-2026-12-06";
/// The JSON format that nightly writes.
const FORMAT_VERSION: u64 = 61;
/// The reference, relative to the repository's root.
const REFERENCE: &str = "docs/API.md";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["api"] => write_reference(),
        ["api", "--check"] => check_reference(),
        ["locks"] => locks::check(&root()),
        _ => Err("usage: cargo xtask api [--check] | locks".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The repository's root: the parent of this crate's folder.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn write_reference() -> Result<(), String> {
    let text = build()?;
    let path = root().join(REFERENCE);
    std::fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))?;
    println!("wrote {REFERENCE}");
    Ok(())
}

fn check_reference() -> Result<(), String> {
    let text = build()?;
    let path = root().join(REFERENCE);
    let found = std::fs::read_to_string(&path).unwrap_or_default();
    if found == text {
        println!("{REFERENCE} matches the code");
        return Ok(());
    }
    let line = found
        .lines()
        .zip(text.lines())
        .position(|(old, new)| old != new)
        .unwrap_or_else(|| found.lines().count().min(text.lines().count()))
        + 1;
    Err(format!(
        "{REFERENCE} differs from the code from line {line}; run `cargo xtask api`"
    ))
}

/// The whole reference: the library's API, then the tool's commands.
fn build() -> Result<String, String> {
    let root = root();
    let json = rustdoc_json(&root)?;
    let mut text = api::render(&json, &root)?;
    text.push_str(&lab_section(&root)?);
    Ok(text)
}

/// The library's rustdoc JSON, with the `research` feature so that its module is included.
fn rustdoc_json(root: &Path) -> Result<serde_json::Value, String> {
    let target = root.join("target").join("xtask-api");
    let status = Command::new("cargo")
        .current_dir(root)
        .env("CARGO_TARGET_DIR", &target)
        .args([
            &format!("+{NIGHTLY}"),
            "rustdoc",
            "--quiet",
            "--locked",
            "--lib",
            "--features",
            "research",
            "--",
            "-Z",
            "unstable-options",
            "--output-format",
            "json",
        ])
        .status()
        .map_err(|error| format!("cargo +{NIGHTLY} rustdoc: {error}"))?;
    if !status.success() {
        return Err(format!(
            "cargo +{NIGHTLY} rustdoc failed; install it with `rustup toolchain install {NIGHTLY}`"
        ));
    }
    let path = target.join("doc").join("stego_core.json");
    let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let json: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    let version = json["format_version"].as_u64().unwrap_or_default();
    if version != FORMAT_VERSION {
        return Err(format!(
            "rustdoc JSON format {version}, this task reads {FORMAT_VERSION}"
        ));
    }
    Ok(json)
}

/// The section of `stego-lab`'s commands: its help, as the tool prints it.
fn lab_section(root: &Path) -> Result<String, String> {
    let output = Command::new("cargo")
        .current_dir(root)
        .args([
            "run",
            "--quiet",
            "--locked",
            "--package",
            "stego-lab",
            "--",
            "help",
        ])
        .output()
        .map_err(|error| format!("stego-lab help: {error}"))?;
    if !output.status.success() {
        return Err("stego-lab help failed".to_owned());
    }
    let help = String::from_utf8(output.stdout).map_err(|_| "stego-lab help: not UTF-8")?;
    Ok(format!(
        "\n## The stego-lab tool\n\nThe measurements' writer in `lab/`, built with the `research` \
         feature. Its help, as `stego-lab help` prints it:\n\n```text\n{help}```\n"
    ))
}
