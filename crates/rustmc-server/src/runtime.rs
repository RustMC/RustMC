//! Lifecycle events that `rustmc-server --run` prints before and around the
//! server, for process supervisors that read stdout.
//!
//! Why: a panel or service manager has to see from the output that the server
//! is up or why it stopped.

use std::fmt;

/// Observable process states around the server's own log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleState {
    Configuring,
    Failed,
}

impl fmt::Display for LifecycleState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Configuring => "configuring",
            Self::Failed => "failed",
        })
    }
}

/// One structured lifecycle event, with no payload or secret fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeEvent {
    pub kind: &'static str,
    pub state: LifecycleState,
    pub elapsed_us: u128,
    pub elapsed_ms: u128,
}

impl RuntimeEvent {
    /// Render stable key-value fields suitable for line-oriented logs.
    pub fn log_line(self) -> String {
        format!(
            "event={} state={} elapsed_us={} elapsed_ms={}",
            self.kind, self.state, self.elapsed_us, self.elapsed_ms
        )
    }
}

#[cfg(test)]
mod tests;
