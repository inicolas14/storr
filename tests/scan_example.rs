//! Runs `examples/scan.rs`, which `cargo test` builds first.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::tempdir;

fn scan(path: &Path, options: &[&str]) -> Output {
    let test = std::env::current_exe().unwrap();
    let program = test
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples")
        .join("scan");
    let program = program.with_extension(std::env::consts::EXE_EXTENSION);
    Command::new(program)
        .arg(path)
        .args(options)
        .output()
        .unwrap()
}

#[test]
fn prints_totals_as_json() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("file"), vec![1; 5_000]).unwrap();

    let output = scan(dir.path(), &["--json"]);

    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success());
    assert_eq!(text.lines().count(), 1, "{text}");
    for part in [
        r#""apparent":5000"#,
        r#""files":1"#,
        r#""folders":0"#,
        r#""unread":0"#,
    ] {
        assert!(text.contains(part), "{part} is not in {text}");
    }
}

#[test]
fn missing_path_is_named_in_the_error() {
    let dir = tempdir().unwrap();

    let output = scan(&dir.path().join("nowhere"), &["--json"]);

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("nowhere"));
}

#[test]
fn unknown_options_are_rejected() {
    let dir = tempdir().unwrap();

    assert_eq!(scan(dir.path(), &["--thread", "4"]).status.code(), Some(2));
    assert_eq!(
        scan(dir.path(), &["--threads", "none"]).status.code(),
        Some(2)
    );
}

#[cfg(windows)]
#[test]
fn audit_agrees_with_direct_lookups() {
    let dir = tempdir().unwrap();
    for i in 0..10 {
        fs::write(dir.path().join(format!("f{i}")), vec![1; 5_000]).unwrap();
    }

    let output = scan(dir.path(), &["--json", "--audit", "2"]);

    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(r#""audited":5"#), "{text}");
    assert!(text.contains(r#""audit_differ":0"#), "{text}");
}

#[cfg(windows)]
#[test]
fn audit_confirms_repeat_links() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a"), "x").unwrap();
    fs::hard_link(dir.path().join("a"), dir.path().join("b")).unwrap();

    let output = scan(dir.path(), &["--json", "--audit", "1"]);

    let text = String::from_utf8(output.stdout).unwrap();
    for part in [
        r#""repeat_links":1"#,
        r#""audit_links":1"#,
        r#""audit_false_links":0"#,
    ] {
        assert!(text.contains(part), "{part} is not in {text}");
    }
}
