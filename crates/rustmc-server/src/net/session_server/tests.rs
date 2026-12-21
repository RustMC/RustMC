//! Unit tests for `net::session_server`, including a local HTTP stand-in for
//! the session server so no test reaches the internet.
//!
//! Why: an answer about another player must never let someone in.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

use super::*;

#[test]
fn parses_a_profile_with_properties() {
    let body = r#"{"id":"b50ad385829d3141a2167e7d7539ba7f","name":"Notch",
        "properties":[{"name":"textures","value":"dmFsdWU=","signature":"c2ln"}]}"#;
    let profile = parse_profile(body, "notch").expect("profile");
    assert_eq!(profile.name, "Notch");
    assert_eq!(profile.uuid[0], 0xb5);
    assert_eq!(profile.properties.len(), 1);
    assert_eq!(profile.properties[0].signature.as_deref(), Some("c2ln"));
}

#[test]
fn rejects_profiles_for_other_players_or_malformed_bodies() {
    let other = r#"{"id":"b50ad385829d3141a2167e7d7539ba7f","name":"jeb_"}"#;
    assert_eq!(parse_profile(other, "Notch"), Err(VerifyError::BadResponse));
    assert_eq!(parse_profile("{}", "Notch"), Err(VerifyError::BadResponse));
    assert_eq!(
        parse_profile("not json", "Notch"),
        Err(VerifyError::BadResponse)
    );
    let bad_id = r#"{"id":"xyz","name":"Notch"}"#;
    assert_eq!(
        parse_profile(bad_id, "Notch"),
        Err(VerifyError::BadResponse)
    );
}

/// Serves one HTTP response and reports the request line it received.
fn serve_once(status: &'static str, body: &'static str) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader.read_line(&mut request_line).expect("request");
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).expect("header") <= 2 {
                break;
            }
        }
        let mut stream = reader.into_inner();
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("respond");
        tx.send(request_line).expect("report");
    });
    (base, rx)
}

#[test]
fn has_joined_sends_the_documented_query_and_reads_the_profile() {
    let (base, request) = serve_once(
        "200 OK",
        r#"{"id":"b50ad385829d3141a2167e7d7539ba7f","name":"Notch","properties":[]}"#,
    );
    let profile = HttpSessionServer::new(&base, &base)
        .has_joined("Notch", "-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1")
        .expect("reachable")
        .expect("joined");
    assert_eq!(profile.name, "Notch");
    let line = request.recv().expect("request line");
    assert!(
        line.starts_with(
            "GET /session/minecraft/hasJoined?username=Notch&serverId=-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1 "
        ),
        "{line}"
    );
}

#[test]
fn no_content_means_not_joined_and_errors_are_unavailable() {
    let (base, _request) = serve_once("204 No Content", "");
    assert_eq!(
        HttpSessionServer::new(&base, &base).has_joined("Notch", "00"),
        Ok(None)
    );
    let (base, _request) = serve_once("500 Internal Server Error", "");
    assert!(matches!(
        HttpSessionServer::new(&base, &base).has_joined("Notch", "00"),
        Err(VerifyError::Unavailable(_))
    ));
}

#[test]
fn account_named_asks_for_the_name_and_reads_the_account() {
    let (base, request) = serve_once(
        "200 OK",
        r#"{"id":"b50ad385829d3141a2167e7d7539ba7f","name":"Notch"}"#,
    );
    let account = HttpSessionServer::new("http://127.0.0.1:1", &format!("{base}/"))
        .account_named("notch")
        .expect("reachable")
        .expect("exists");
    assert_eq!(account.name, "Notch");
    let line = request.recv().expect("request line");
    assert!(
        line.starts_with("GET /minecraft/profile/lookup/name/notch "),
        "{line}"
    );
}

#[test]
fn unknown_names_are_none_and_failures_are_errors() {
    let (base, _request) = serve_once("404 Not Found", r#"{"errorMessage":"none"}"#);
    assert_eq!(
        HttpSessionServer::new(&base, &base).account_named("Nobody"),
        Ok(None)
    );
    let (base, _request) = serve_once("429 Too Many Requests", "");
    assert!(matches!(
        HttpSessionServer::new(&base, &base).account_named("Notch"),
        Err(VerifyError::Unavailable(_))
    ));
    // Nothing listens there, so an answer proves that no request was made.
    let nowhere = HttpSessionServer::new("http://127.0.0.1:1", "http://127.0.0.1:1");
    assert_eq!(nowhere.account_named("../name?x"), Ok(None));
}
