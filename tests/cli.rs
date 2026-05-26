//! End-to-end CLI tests. Builds the binary via Cargo's automatic
//! CARGO_BIN_EXE_scour env var and shells out to it.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use tempfile::TempDir;

fn scour() -> Command {
    Command::new(env!("CARGO_BIN_EXE_scour"))
}

fn write(p: &Path, content: &str) {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, content).unwrap();
}

#[test]
fn prints_matching_lines_with_path_and_line_number() {
    let tmp = TempDir::new().unwrap();
    write(&tmp.path().join("a.txt"), "one fish\ntwo fish\nred fish\nblue fish\n");

    let out = scour()
        .args(["red", tmp.path().to_str().unwrap()])
        .args(["--color", "never"])
        .output()
        .unwrap();
    assert!(out.status.success(), "exit code: {}", out.status);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("a.txt"));
    assert!(stdout.contains("3:red fish"));
}

#[test]
fn exit_code_one_when_nothing_matches() {
    let tmp = TempDir::new().unwrap();
    write(&tmp.path().join("a.txt"), "hello world\n");

    let out = scour()
        .args(["NONEXISTENT", tmp.path().to_str().unwrap()])
        .args(["--color", "never"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.is_empty(), "stdout was: {stdout:?}");
}

#[test]
fn exit_code_two_on_an_invalid_pattern() {
    let tmp = TempDir::new().unwrap();
    write(&tmp.path().join("a.txt"), "anything\n");

    let out = scour()
        .args(["[", tmp.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("invalid pattern"), "stderr: {stderr:?}");
}

#[test]
fn fixed_strings_treats_regex_metacharacters_as_literals() {
    let tmp = TempDir::new().unwrap();
    write(&tmp.path().join("a.txt"), "a.b\naxb\n");

    let out = scour()
        .args(["-F", "a.b", tmp.path().to_str().unwrap()])
        .args(["--color", "never"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("a.b"));
    assert!(!stdout.contains("axb"));
}

#[test]
fn files_with_matches_prints_one_path_per_file_no_lines() {
    let tmp = TempDir::new().unwrap();
    write(&tmp.path().join("a.txt"), "hit\nhit\nhit\n");
    write(&tmp.path().join("b.txt"), "no\n");

    let out = scour()
        .args(["-l", "hit", tmp.path().to_str().unwrap()])
        .args(["--color", "never"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(lines.len(), 1, "expected one path, got {stdout:?}");
    assert!(lines[0].ends_with("a.txt"));
}

#[test]
fn count_mode_reports_match_total_per_file() {
    let tmp = TempDir::new().unwrap();
    write(&tmp.path().join("a.txt"), "x\nx\ny\nx\n");

    let out = scour()
        .args(["-c", "x", tmp.path().to_str().unwrap()])
        .args(["--color", "never"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("3"), "expected count 3, got {stdout:?}");
}

#[test]
fn searches_stdin_when_no_paths_and_input_is_piped() {
    let mut child = scour()
        .args(["--color", "never", "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.as_mut().unwrap().write_all(b"the cat sat\non a mat\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("the cat sat"));
}

#[test]
fn gitignored_files_are_skipped_in_a_real_tree() {
    let tmp = TempDir::new().unwrap();
    write(&tmp.path().join(".gitignore"), "*.log\n");
    write(&tmp.path().join("keep.txt"), "needle\n");
    write(&tmp.path().join("drop.log"), "needle\n");

    let out = scour()
        .args(["needle", tmp.path().to_str().unwrap()])
        .args(["--color", "never"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("keep.txt"));
    assert!(!stdout.contains("drop.log"));
}
