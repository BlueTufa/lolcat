//! Black-box tests for the built `lolcat` binary.
//!
//! Stdout is always a pipe here, so colour must be disabled and output is
//! plain text. Colour/terminal behaviour is covered by unit tests and
//! manual PTY checks instead.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn run_lolcat(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lolcat"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn lolcat");

    // Write stdin on a thread so large inputs cannot deadlock against a
    // full stdout pipe while `wait_with_output` is draining it.
    let mut stdin_handle = child.stdin.take().expect("child stdin");
    let stdin_data = stdin.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin_handle.write_all(&stdin_data);
    });

    let output = child.wait_with_output().expect("wait for lolcat");
    let _ = writer.join();
    output
}

fn write_temp_file(name: &str, bytes: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("lolcat-cli-{}-{}", std::process::id(), name));
    fs::write(&path, bytes).expect("write temp file");
    path
}

#[test]
fn stdin_with_no_args_echoes_input() {
    let output = run_lolcat(&[], b"hello\nworld\n");

    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(output.stdout, b"hello\nworld\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn stdin_dash_reads_stdin() {
    let output = run_lolcat(&["-"], b"from dash\n");

    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(output.stdout, b"from dash\n");
}

#[test]
fn stdin_empty_input_produces_no_output() {
    let output = run_lolcat(&[], b"");

    assert!(output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn stdin_missing_final_newline_is_preserved() {
    let output = run_lolcat(&[], b"abc");

    assert!(output.status.success());
    assert_eq!(output.stdout, b"abc");
}

#[test]
fn stdin_crlf_is_normalized() {
    let output = run_lolcat(&[], b"a\r\nb\r\n");

    assert!(output.status.success());
    assert_eq!(output.stdout, b"a\nb\n");
}

#[test]
fn piped_output_contains_no_ansi_escapes() {
    let output = run_lolcat(&[], b"hello\n");

    assert!(output.status.success());
    assert!(!output.stdout.contains(&0x1b));
}

#[test]
fn file_input_is_echoed() {
    let path = write_temp_file("file-input.txt", b"from a file\nsecond line\n");
    let output = run_lolcat(&[path.to_str().unwrap()], b"");
    let _ = fs::remove_file(&path);

    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(output.stdout, b"from a file\nsecond line\n");
}

#[test]
fn file_missing_trailing_newline_is_preserved() {
    let path = write_temp_file("no-trailing-newline.txt", b"abc");
    let output = run_lolcat(&[path.to_str().unwrap()], b"");
    let _ = fs::remove_file(&path);

    assert!(output.status.success());
    assert_eq!(output.stdout, b"abc");
}

#[test]
fn file_invalid_utf8_is_lossy_not_fatal() {
    let path = write_temp_file("invalid-utf8.txt", b"bad \xff\xfe bytes\nsecond\n");
    let output = run_lolcat(&[path.to_str().unwrap()], b"");
    let _ = fs::remove_file(&path);

    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(
        output.stdout,
        "bad \u{FFFD}\u{FFFD} bytes\nsecond\n".as_bytes()
    );
}

#[test]
fn multiple_files_are_echoed_in_order() {
    let first = write_temp_file("multi-1.txt", b"first\n");
    let second = write_temp_file("multi-2.txt", b"second\n");
    let output = run_lolcat(&[first.to_str().unwrap(), second.to_str().unwrap()], b"");
    let _ = fs::remove_file(&first);
    let _ = fs::remove_file(&second);

    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(output.stdout, b"first\nsecond\n");
}

#[test]
fn file_then_dash_reads_file_then_stdin() {
    let path = write_temp_file("file-then-dash.txt", b"from file\n");
    let output = run_lolcat(&[path.to_str().unwrap(), "-"], b"from stdin\n");
    let _ = fs::remove_file(&path);

    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(output.stdout, b"from file\nfrom stdin\n");
}

#[test]
fn missing_file_exits_one() {
    let output = run_lolcat(&["/definitely/not/here/lolcat-test"], b"");

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("lolcat:"), "stderr: {}", stderr);
}

#[test]
fn directory_exits_one() {
    let output = run_lolcat(&[std::env::temp_dir().to_str().unwrap()], b"");

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
}

#[test]
fn many_stdin_lines_do_not_overflow_the_stack() {
    let input = "x\n".repeat(100_000);
    let output = run_lolcat(&[], input.as_bytes());

    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    assert_eq!(output.stdout.len(), 200_000);
}
