#![forbid(unsafe_code)]

//! The `rustmc-server` binary: runs the server of the current folder, or a
//! TOML configuration, until it is stopped.
//!
//! Why: server owners and panels start this program, so its options, messages
//! and exit codes are the way they control it.

use std::{
    cell::Cell,
    io::{self, Write},
    path::Path,
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

use rustmc_server::runtime::{LifecycleState, RuntimeEvent};
use rustmc_server::server::{
    config::ServerConfig,
    launch::{Options, Stop, prepare},
};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    flag,
};

/// The usual memory manager of Linux keeps what was freed between data still in
/// use, which grew to gigabytes while players explored. This one gives it back
/// within seconds (docs/BENCHMARKS.md). Windows and macOS keep their own.
#[cfg(target_os = "linux")]
#[global_allocator]
static MEMORY: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

const HELP: &str = "\
RustMC, a Minecraft server.

Usage:
  rustmc-server [nogui] [--port <number>]
      Runs the server in this folder, with its server.properties. The first
      start writes the settings and prepares the official data.
  rustmc-server --run <path>
      Runs with a TOML configuration that has a [server] table.
  rustmc-server --check-config <path>
  rustmc-server --version
  rustmc-server --help

Exit codes: 0 clean stop, 2 usage error, 3 configuration error, 4 startup error, 5 error while running.";

fn print_event(event: RuntimeEvent) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{}", event.log_line());
    let _ = stdout.flush();
}

fn control_event(kind: &'static str, state: LifecycleState, started: Instant) {
    let elapsed_us = started.elapsed().as_micros();
    print_event(RuntimeEvent {
        kind,
        state,
        elapsed_us,
        elapsed_ms: elapsed_us / 1000,
    });
}

/// A flag that Ctrl-C and a request to terminate set.
fn shutdown_flag(started: Instant) -> Result<Arc<AtomicBool>, i32> {
    let shutdown = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        if let Err(error) = flag::register(signal, Arc::clone(&shutdown)) {
            control_event("failed", LifecycleState::Failed, started);
            eprintln!("startup error: could not register shutdown signal: {error}");
            return Err(4);
        }
    }
    Ok(shutdown)
}

fn serve(config: ServerConfig, shutdown: Arc<AtomicBool>, started: Instant) -> i32 {
    // Whether the port opened: an error before it is a startup error.
    let bound = Cell::new(false);
    let ready = |_| {
        bound.set(true);
        // The official server's words, which panels wait for.
        let seconds = started.elapsed().as_secs_f64();
        println!("Done ({seconds:.3}s)! For help, type \"help\"");
    };
    match rustmc_server::server::run(config, shutdown, None, ready) {
        Ok(()) => 0,
        Err(error) if !bound.get() => {
            eprintln!("startup error: {error}");
            4
        }
        Err(error) => {
            eprintln!("server error: {error}");
            5
        }
    }
}

/// Runs the server of the current folder.
fn launch(args: &[String], started: Instant) -> i32 {
    let options = match Options::parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("usage error: {error}. Use --help.");
            return 2;
        }
    };
    println!("{}", rustmc_server::version());
    let config = match prepare(Path::new("."), &options) {
        Ok(config) => config,
        Err(Stop::Eula) => return 0,
        Err(Stop::Setting(error)) => {
            eprintln!("configuration error: {error}");
            return 3;
        }
        Err(Stop::Data(error)) => {
            eprintln!("startup error: {error}");
            return 4;
        }
    };
    // Only now, so that Ctrl-C ends a download at once.
    match shutdown_flag(started) {
        Ok(shutdown) => serve(config, shutdown, started),
        Err(code) => code,
    }
}

fn print_notices(config: &rustmc_server::Config) {
    for notice in &config.notices {
        eprintln!("configuration notice: {notice}");
    }
}

fn run(path: &Path, started: Instant) -> i32 {
    let shutdown = match shutdown_flag(started) {
        Ok(shutdown) => shutdown,
        Err(code) => return code,
    };
    control_event("process_started", LifecycleState::Configuring, started);
    let config = match rustmc_server::check_config(path) {
        Ok(config) => config,
        Err(error) => {
            control_event("failed", LifecycleState::Failed, started);
            eprintln!("configuration error: {error}");
            return 3;
        }
    };
    print_notices(&config);
    control_event("config_validated", LifecycleState::Configuring, started);
    let mut server = config.server;
    server.console = true;
    serve(server, shutdown, started)
}

fn main() {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.as_slice() {
        [flag] if flag == "--help" => {
            println!("{HELP}");
            0
        }
        [flag] if flag == "--version" => {
            println!("{}", rustmc_server::version());
            0
        }
        [flag, path] if flag == "--check-config" => {
            match rustmc_server::check_config(Path::new(path)) {
                Ok(config) => {
                    print_notices(&config);
                    println!("RustMC configuration is valid (schema version 1).");
                    0
                }
                Err(error) => {
                    eprintln!("configuration error: {error}");
                    3
                }
            }
        }
        [flag, path] if flag == "--run" => run(Path::new(path), started),
        [flag] if flag == "--run" || flag == "--check-config" => {
            eprintln!("usage error: {flag} needs a path. Use --help.");
            2
        }
        args => launch(args, started),
    };
    std::process::exit(code);
}
