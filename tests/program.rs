//! Runs the real program, as far as that works without a terminal.

use std::fs::{self, File};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use tempfile::tempdir;

fn program() -> PathBuf {
    // `CARGO_BIN_EXE_storr` would be a Windows path in Linux tests that were built on Windows.
    let test = std::env::current_exe().unwrap();
    let folder = test.parent().unwrap().parent().unwrap();
    folder
        .join("storr")
        .with_extension(std::env::consts::EXE_EXTENSION)
}

fn storr(arguments: &[&str]) -> Output {
    let mut command = Command::new(program());
    command
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn version() {
    let output = storr(&["--version"]);
    assert_eq!(text(&output.stdout).trim_end(), "storr 0.1.0");
    assert!(output.status.success());
}

#[test]
fn help_lists_options_and_keys() {
    let output = storr(&["--help"]);
    let help = text(&output.stdout);
    for expected in [
        "[PATH]",
        "--no-motion",
        "--help",
        "--version",
        "NO_COLOR",
        "Arrows",
        "hjkl",
        "Enter",
        "Backspace",
    ] {
        assert!(
            help.contains(expected),
            "{expected} is missing from:\n{help}"
        );
    }
    for key in ["s", "r", "q"] {
        let is_there = |line: &str| line.trim_start().starts_with(&format!("{key} "));
        assert!(help.lines().any(is_there), "{key} is missing from:\n{help}");
    }
    assert!(output.status.success());
}

#[test]
fn unknown_options_are_refused() {
    for arguments in [&["--no-moton"][..], &["-x"], &["one", "two"]] {
        let output = storr(arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(text(&output.stderr).contains(arguments.last().unwrap()));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn missing_paths_are_named() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("missing");
    let output = storr(&[missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains(missing.to_str().unwrap()));

    let file = dir.path().join("file");
    fs::write(&file, "x").unwrap();
    let output = storr(&[file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains(file.to_str().unwrap()));
}

/// Tab completion can put any file name on the command line.
#[test]
fn error_messages_are_safe_to_show() {
    let nasty = "\x1b]0;title\x07\x1b[31mred";
    for arguments in [&[nasty][..], &["one", nasty], &[&format!("-{nasty}")]] {
        let output = storr(arguments);
        assert!(!output.status.success());
        let message = text(&output.stderr);
        assert!(message.contains("red"), "{message:?}");
        let is_unsafe = |c: char| c.is_control() && !matches!(c, '\n' | '\r');
        assert!(!message.contains(is_unsafe), "{message:?}");
    }
}

#[test]
fn output_to_a_file_is_refused() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("out.txt");
    let output = Command::new(program())
        .stdin(Stdio::null())
        .stdout(File::create(&path).unwrap())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("storr needs a terminal to draw in"));
    assert_eq!(fs::read(&path).unwrap(), b"");
}
