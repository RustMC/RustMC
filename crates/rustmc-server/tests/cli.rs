#![forbid(unsafe_code)]

//! Integration tests for the `rustmc-server` binary: CLI flags, config validation and exit codes.

use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustmc-test-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, contents: &str) -> PathBuf {
        let path = self.0.join("config.toml");
        fs::write(&path, contents).unwrap();
        path
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rustmc-server"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn help_and_version() {
    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("--check-config <path>"));
    let version = run(&["--version"]);
    assert_eq!(version.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn one_command_asks_for_the_eula_and_then_for_java() {
    let dir = TempDir::new();
    let start = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rustmc-server"))
            .args(args)
            .current_dir(&dir.0)
            // No Java to be found, so nothing is downloaded.
            .env("JAVA_HOME", &dir.0)
            .output()
            .unwrap()
    };
    let first = start(&["nogui"]);
    assert_eq!(first.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&first.stdout).contains("agree to the EULA"));
    fs::write(dir.0.join("eula.txt"), "eula=true").unwrap();
    let second = start(&[]);
    assert_eq!(second.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&second.stderr).contains("Java 25"));
    fs::write(dir.0.join("server.properties"), "server-port=none").unwrap();
    let wrong = start(&[]);
    assert_eq!(wrong.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("server-port"));
}

#[test]
fn valid_and_invalid_configurations() {
    let dir = TempDir::new();
    let server = "\n[server]\nregistry_manifest = 'm.toml'\nregistry_table = 't.tsv'\nregistries_report = 'r.json'";
    let with_server = |head: &str| format!("{head}{server}");
    let cases = [
        (
            with_server("schema_version = 1\nlog_level = 'info'"),
            0,
            "valid",
        ),
        (
            "schema_version = 1\nlog_level =".to_owned(),
            3,
            "malformed TOML",
        ),
        (
            with_server("schema_version = 1\nlog_level = 'info'\nextra = 4"),
            3,
            "unknown",
        ),
        (
            with_server("schema_version = 9\nlog_level = 'info'"),
            3,
            "unsupported",
        ),
        (
            with_server("schema_version = 1\nlog_level = 'private-token'"),
            3,
            "invalid",
        ),
        (with_server("log_level = 'info'"), 3, "missing"),
        (
            "schema_version = 1\nlog_level = 'info'".to_owned(),
            3,
            "missing required table `server`",
        ),
        (
            with_server("schema_version = 1\nlog_level = 'info'\n[listener]\nport = 25565"),
            3,
            "removed terrain preview",
        ),
    ];
    for (contents, code, expected) in cases {
        let path = dir.file(&contents);
        let output = run(&["--check-config", path.to_str().unwrap()]);
        assert_eq!(output.status.code(), Some(code), "{contents}");
        let message = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(message.contains(expected), "{message}");
        assert!(!message.contains("private-token"));
        assert!(!message.contains("panicked"));
        assert_eq!(fs::read_to_string(path).unwrap(), contents);
    }
    let missing = dir.0.join("missing.toml");
    let output = run(&["--check-config", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("could not read"));
}

#[test]
fn usage_errors() {
    for args in [
        vec!["--check-config"],
        vec!["--bad"],
        vec!["--help", "extra"],
    ] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("usage error"));
    }
}
