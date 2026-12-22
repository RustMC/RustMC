#![forbid(unsafe_code)]

//! Integration tests for the `rustmc-server` binary: CLI flags, config validation and exit codes.
//!
//! Why: panels and scripts depend on the options and exit codes of the built
//! program.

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
        (with_server("schema_version = 1"), 0, "valid"),
        (
            with_server("schema_version = 1\nlog_level = 'info'"),
            0,
            "configuration notice: `log_level`",
        ),
        ("schema_version =".to_owned(), 3, "malformed TOML"),
        (with_server("schema_version = 1\nextra = 4"), 3, "unknown"),
        (with_server("schema_version = 9"), 3, "unsupported"),
        (
            with_server("schema_version = 'private-token'"),
            3,
            "must be the integer 1",
        ),
        (with_server(""), 3, "missing"),
        (
            "schema_version = 1".to_owned(),
            3,
            "missing required table `server`",
        ),
        (
            with_server("schema_version = 1\n[listener]\nport = 25565"),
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

/// The three files a `[server]` table needs, at paths that do not exist.
const MISSING_SERVER_FILES: &str = "[server]\nregistry_manifest = 'missing/registries.toml'\nregistry_table = 'missing/blocks.json'\nregistries_report = 'missing/registries.json'\n";

fn messages(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn run_needs_a_server_table() {
    let dir = TempDir::new();
    let path = dir.file("schema_version = 1\n");
    let output = run(&["--run", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3));
    let message = messages(&output);
    assert!(
        message.contains("missing required table `server`"),
        "{message}"
    );
    assert!(!message.contains("panicked"));
}

#[test]
fn run_refuses_the_removed_listener_table() {
    let dir = TempDir::new();
    let path = dir.file(&format!(
        "schema_version = 1\n[listener]\nport = 25565\n{MISSING_SERVER_FILES}"
    ));
    let output = run(&["--run", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3));
    let message = messages(&output);
    assert!(message.contains("removed terrain preview"), "{message}");
}

#[test]
fn a_server_without_its_data_stops_with_a_startup_error() {
    let dir = TempDir::new();
    let path = dir.file(&format!("schema_version = 1\n{MISSING_SERVER_FILES}"));
    let output = run(&["--run", path.to_str().unwrap()]);
    let message = messages(&output);
    assert_eq!(output.status.code(), Some(4), "{message}");
    assert!(
        message.contains("startup error: registry manifest"),
        "{message}"
    );
    assert!(!message.contains("panicked"));
    assert!(!message.contains("Done ("));
}

/// The real server, started the way operators start it: `nogui` in a folder
/// with `eula.txt` and `server.properties`. It needs the official 26.3 data,
/// which RustMC may not ship or download in CI: set
/// `RUSTMC_TEST_OFFICIAL_DATA` to an `official-26-3` folder that a first start
/// of `rustmc-server` prepared, then run `cargo test -- --ignored`.
#[cfg(unix)]
mod real_server {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        process::{Child, Stdio},
        sync::mpsc::{self, Receiver},
        thread,
        time::Duration,
    };

    /// Bounds a hung process, not normal startup (generation of the spawn
    /// area can take a while on a slow machine).
    const LINE_TIMEOUT: Duration = Duration::from_secs(180);
    const NEEDS_DATA: &str = "set RUSTMC_TEST_OFFICIAL_DATA to a prepared official-26-3 folder";

    /// A server folder linked to the prepared official data, which the
    /// server only reads when the folder exists.
    fn server_folder(dir: &TempDir, ip: &str, port: u16) -> PathBuf {
        let data = std::env::var_os("RUSTMC_TEST_OFFICIAL_DATA").expect(NEEDS_DATA);
        let folder = dir.0.join("server");
        fs::create_dir(&folder).unwrap();
        std::os::unix::fs::symlink(data, folder.join("official-26-3")).unwrap();
        fs::write(folder.join("eula.txt"), "eula=true\n").unwrap();
        fs::write(
            folder.join("server.properties"),
            format!(
                "server-ip={ip}\nserver-port={port}\nonline-mode=false\nview-distance=2\nlevel-name=world\n"
            ),
        )
        .unwrap();
        folder
    }

    /// Stops the server when a test ends early, so a failed assertion leaves
    /// no process behind that holds the port and the folder.
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            // Both fail once the process has already exited; that is fine.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn start(folder: &std::path::Path) -> (Server, Receiver<String>) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rustmc-server"))
            .arg("nogui")
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, lines) = mpsc::channel();
        for stream in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let tx = tx.clone();
            thread::spawn(move || {
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        (Server(child), lines)
    }

    fn wait_for(lines: &Receiver<String>, text: &str) -> String {
        loop {
            let line = lines
                .recv_timeout(LINE_TIMEOUT)
                .unwrap_or_else(|_| panic!("no line containing {text:?}"));
            if line.contains(text) {
                return line;
            }
        }
    }

    #[test]
    #[ignore = "needs the official 26.3 data; see the module comment"]
    fn ctrl_c_stops_the_server_and_saves_the_world() {
        let dir = TempDir::new();
        let folder = server_folder(&dir, "127.0.0.1", 0);
        let (mut server, lines) = start(&folder);
        wait_for(&lines, "Done (");
        let status = Command::new("kill")
            .args(["-INT", &server.0.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
        let saved = wait_for(&lines, "event=world_saved");
        assert!(saved.contains("complete=true"), "{saved}");
        wait_for(&lines, "event=server_stopped");
        assert_eq!(server.0.wait().unwrap().code(), Some(0));
        // RustMC's own level data, beside the vanilla layout (see
        // `storage::world_files`).
        assert!(folder.join("world/rustmc/level.dat").is_file());
    }

    #[test]
    #[ignore = "needs the official 26.3 data; see the module comment"]
    fn a_busy_port_is_a_clear_startup_error() {
        let dir = TempDir::new();
        let taken = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let folder = server_folder(&dir, "127.0.0.1", port);
        let (mut server, lines) = start(&folder);
        let error = wait_for(&lines, "startup error");
        assert!(
            error.contains(&format!("cannot listen on 127.0.0.1:{port}")),
            "{error}"
        );
        assert_eq!(server.0.wait().unwrap().code(), Some(4));
        drop(taken);
    }
}
