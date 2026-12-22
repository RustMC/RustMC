//! Unit tests for `lib`.
//!
//! Why: old and wrong configuration files should get a helpful message.

use super::*;

const SERVER: &str = "[server]\nregistry_manifest = 'm.toml'\nregistry_table = 't.tsv'\nregistries_report = 'r.json'\n";

fn with_server(head: &str) -> String {
    format!("{head}\n{SERVER}")
}

#[test]
fn accepts_supported_values_and_a_server_table() {
    let parsed = parse_config(&with_server("schema_version = 1")).unwrap();
    assert!(parsed.notices.is_empty());
    assert_eq!(
        parsed.server.registry_table,
        std::path::PathBuf::from("t.tsv")
    );
}

#[test]
fn rejects_schema_and_fields() {
    assert!(
        parse_config(&with_server("schema_version = 2"))
            .unwrap_err()
            .contains("unsupported")
    );
    assert!(
        parse_config(&with_server("schema_version = 1\nsecret = 'x'"))
            .unwrap_err()
            .contains("unknown")
    );
}

#[test]
fn the_server_table_is_required() {
    assert!(
        parse_config("schema_version = 1\n")
            .unwrap_err()
            .contains("`server`")
    );
}

#[test]
fn the_removed_preview_listener_is_refused_with_a_clear_reason() {
    let error =
        parse_config(&with_server("schema_version = 1\n[listener]\nport = 25565")).unwrap_err();
    assert!(error.contains("removed terrain preview"), "{error}");
}

#[test]
fn does_not_echo_invalid_value() {
    let error = parse_config("schema_version = 'secret-value'").unwrap_err();
    assert!(!error.contains("secret-value"));
}

#[test]
fn an_old_log_level_still_starts_with_a_notice() {
    let parsed = parse_config(&with_server("schema_version = 1\nlog_level = 'info'")).unwrap();
    assert_eq!(parsed.notices.len(), 1);
    assert!(parsed.notices[0].contains("log_level"));
}
