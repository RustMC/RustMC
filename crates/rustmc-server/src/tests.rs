//! Unit tests for `lib`.

use super::*;

const SERVER: &str = "[server]\nregistry_manifest = 'm.toml'\nregistry_table = 't.tsv'\nregistries_report = 'r.json'\n";

fn with_server(head: &str) -> String {
    format!("{head}\n{SERVER}")
}

#[test]
fn accepts_supported_values_and_a_server_table() {
    let parsed = parse_config(&with_server("schema_version = 1\nlog_level = 'trace'")).unwrap();
    assert_eq!(parsed.log_level, LogLevel::Trace);
    assert_eq!(
        parsed.server.registry_table,
        std::path::PathBuf::from("t.tsv")
    );
}

#[test]
fn rejects_schema_and_fields() {
    assert!(
        parse_config(&with_server("schema_version = 2\nlog_level = 'info'"))
            .unwrap_err()
            .contains("unsupported")
    );
    assert!(
        parse_config(&with_server(
            "schema_version = 1\nlog_level = 'info'\nsecret = 'x'"
        ))
        .unwrap_err()
        .contains("unknown")
    );
    assert!(
        parse_config(&with_server("schema_version = 1\nlog_level = 'loud'"))
            .unwrap_err()
            .contains("log_level")
    );
}

#[test]
fn the_server_table_is_required() {
    assert!(
        parse_config("schema_version = 1\nlog_level = 'info'\n")
            .unwrap_err()
            .contains("`server`")
    );
}

#[test]
fn the_removed_preview_listener_is_refused_with_a_clear_reason() {
    let error = parse_config(&with_server(
        "schema_version = 1\nlog_level = 'info'\n[listener]\nport = 25565",
    ))
    .unwrap_err();
    assert!(error.contains("removed terrain preview"), "{error}");
}

#[test]
fn does_not_echo_invalid_value() {
    let error = parse_config("schema_version = 'secret-value'\nlog_level = 'info'").unwrap_err();
    assert!(!error.contains("secret-value"));
}
