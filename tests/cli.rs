// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI integration tests for sigmaos-fallocate.

use std::process::Command;

fn fallocate(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sigmaos-fallocate"))
        .args(args)
        .output()
        .unwrap()
}

fn tmpfile(tag: &str) -> String {
    format!("/tmp/fa-cli-{}-{}", std::process::id(), tag)
}

#[test]
fn version_string() {
    let o = fallocate(&["-V"]);
    assert!(o.status.success());
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        "fallocate from util-linux 2.41.3"
    );
}

#[test]
fn no_filename() {
    let o = fallocate(&[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no filename specified"));
}

#[test]
fn no_length() {
    let f = tmpfile("nolen");
    let o = fallocate(&[&f]);
    std::fs::remove_file(&f).ok();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no length argument specified"));
}

#[test]
fn allocates_file() {
    let f = tmpfile("alloc");
    let _ = std::fs::remove_file(&f);
    let o = fallocate(&["-l", "8K", &f]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::metadata(&f).unwrap().len(), 8192);
    std::fs::remove_file(&f).ok();
}

#[test]
fn creates_missing_file() {
    let f = tmpfile("create");
    let _ = std::fs::remove_file(&f);
    let o = fallocate(&["-l", "4K", &f]);
    assert!(o.status.success());
    assert_eq!(std::fs::metadata(&f).unwrap().len(), 4096);
    std::fs::remove_file(&f).ok();
}

#[test]
fn verbose_allocated() {
    let f = tmpfile("verb");
    let _ = std::fs::remove_file(&f);
    let o = fallocate(&["-v", "-l", "8K", &f]);
    assert!(o.status.success());
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("8 KiB (8192 bytes) allocated."), "got: {out}");
    std::fs::remove_file(&f).ok();
}

#[test]
fn invalid_length() {
    let f = tmpfile("badlen");
    let o = fallocate(&["-l", "abc", &f]);
    std::fs::remove_file(&f).ok();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("invalid length value specified"));
}

#[test]
fn invalid_offset() {
    let f = tmpfile("badoff");
    let o = fallocate(&["-o", "-1", "-l", "4K", &f]);
    std::fs::remove_file(&f).ok();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("invalid offset value specified"));
}

#[test]
fn mutually_exclusive_modes() {
    let f = tmpfile("excl");
    let o = fallocate(&["-p", "-c", "-o", "0", "-l", "4K", &f]);
    std::fs::remove_file(&f).ok();
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("mutually exclusive arguments:"), "got: {err}");
    assert!(err.contains("--collapse-range"));
    assert!(err.contains("--zero-range"));
}

#[test]
fn n_conflicts_with_mode_ops() {
    let f = tmpfile("excln");
    let o = fallocate(&["-n", "-c", "-o", "0", "-l", "4K", &f]);
    std::fs::remove_file(&f).ok();
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("--keep-size"), "got: {err}");
}

#[test]
fn keep_size_with_punch_ok() {
    // -p implies KEEP_SIZE; explicit -n does not conflict with -p
    let f = tmpfile("pn");
    std::fs::write(&f, vec![1u8; 8192]).unwrap();
    let o = fallocate(&["-p", "-n", "-o", "0", "-l", "4K", &f]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::metadata(&f).unwrap().len(), 8192);
    std::fs::remove_file(&f).ok();
}

#[test]
fn unexpected_extra_arg() {
    let f = tmpfile("extra");
    let o = fallocate(&["-l", "1K", &f, "extra"]);
    std::fs::remove_file(&f).ok();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("unexpected number of arguments"));
}

#[test]
fn getopt_error_gets_try_help() {
    let o = fallocate(&["--bogus"]);
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("unrecognized option '--bogus'"));
    assert!(err.contains("Try 'fallocate --help'"));
}

#[test]
fn semantic_error_no_try_help() {
    let o = fallocate(&[]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!err.contains("Try 'fallocate --help'"));
}

#[test]
fn octal_and_hex_lengths() {
    let f1 = tmpfile("oct");
    let f2 = tmpfile("hex");
    let _ = fallocate(&["-l", "010", &f1]);
    let _ = fallocate(&["-l", "0x10", &f2]);
    assert_eq!(std::fs::metadata(&f1).unwrap().len(), 8);
    assert_eq!(std::fs::metadata(&f2).unwrap().len(), 16);
    std::fs::remove_file(&f1).ok();
    std::fs::remove_file(&f2).ok();
}

#[test]
fn dig_holes_reports_converted() {
    let f = tmpfile("dig");
    let mut data = vec![0xCDu8; 4096];
    data.extend(std::iter::repeat(0u8).take(4096));
    std::fs::write(&f, &data).unwrap();
    let o = fallocate(&["-v", "-d", &f]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("converted to sparse holes."), "got: {out}");
    std::fs::remove_file(&f).ok();
}

#[test]
fn punch_hole_verbose() {
    let f = tmpfile("punch");
    std::fs::write(&f, vec![7u8; 8192]).unwrap();
    let o = fallocate(&["-v", "-p", "-o", "0", "-l", "4K", &f]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("hole created."), "got: {out}");
    assert_eq!(std::fs::metadata(&f).unwrap().len(), 8192);
    std::fs::remove_file(&f).ok();
}
