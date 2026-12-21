//! Record the commit the server is built from, for `--version` and
//! `/version`.
//!
//! Why: a bug report is only useful when it names the exact code that ran.

use std::process::Command;

/// What a git command prints, or `None` outside a repository or without git.
fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_owned())
}

/// The short commit id, marked when the sources differ from that commit.
fn commit() -> String {
    // Changes with every commit and checkout, also in linked worktrees.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo::rerun-if-changed={log}");
    }
    println!("cargo::rerun-if-changed=src");
    let Some(id) = git(&["rev-parse", "--short=7", "HEAD"]) else {
        return "unknown commit".to_owned();
    };
    let changed = git(&["status", "--porcelain", "--untracked-files=no"]);
    let mark = if changed.is_some_and(|list| !list.is_empty()) {
        " with local changes"
    } else {
        ""
    };
    format!("{id}{mark}")
}

fn main() {
    println!("cargo::rustc-env=RUSTMC_COMMIT={}", commit());
    let date = git(&["show", "--no-patch", "--format=%cs", "HEAD"])
        .map_or_else(String::new, |date| format!(" from {date}"));
    println!("cargo::rustc-env=RUSTMC_COMMIT_DATE={date}");
}
