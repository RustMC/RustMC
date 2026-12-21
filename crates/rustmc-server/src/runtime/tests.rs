//! Unit tests for `runtime`.

use super::*;

#[test]
fn log_line_has_stable_fields() {
    let event = RuntimeEvent {
        kind: "config_validated",
        state: LifecycleState::Configuring,
        elapsed_us: 1_500,
        elapsed_ms: 1,
    };
    assert_eq!(
        event.log_line(),
        "event=config_validated state=configuring elapsed_us=1500 elapsed_ms=1"
    );
    assert_eq!(LifecycleState::Failed.to_string(), "failed");
}
