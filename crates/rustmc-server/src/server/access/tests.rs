//! Unit tests for the whitelist and ban files.
//!
//! Why: server owners edit these files by hand and bring them from other
//! servers.

use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::net::identity::offline_uuid;

/// Where the players of these tests connect from.
const HOME: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

fn temp_dir(tag: &str) -> PathBuf {
    let mut dir = std::env::temp_dir();
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    dir.push(format!("rustmc-access-{tag}-{pid}-{nanos}"));
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn shared(dir: &Path, whitelist_on: bool, ops: &[[u8; 16]]) -> SharedAccess {
    SharedAccess::new(
        AccessControl::load(
            &dir.join("whitelist.json"),
            &dir.join("banned-players.json"),
            &dir.join("banned-ips.json"),
            whitelist_on,
            false,
            ops.iter().copied(),
        )
        .expect("lists"),
    )
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json")
}

#[test]
fn file_dates_read_with_their_offset_and_refuse_impossible_ones() {
    let at = parse_date("2026-12-17 21:28:07 +0530").expect("parse");
    assert_eq!(at, parse_date("2026-12-17 15:58:07 +0000").expect("utc"));
    assert_eq!(
        parse_date("1970-01-01 00:00:00 +0000"),
        Some(Timestamp::UNIX_EPOCH)
    );
    for bad in [
        "",
        "forever",
        "2026-00-10 00:00:00 +0000",
        "2026-02-30 00:00:00 +0000",
        "2026-12-00 00:00:00 +0000",
        "99999999-01-01 00:00:00 +0000",
        "2026-12-17 25:00:00 +0000",
        "2026-12-17 21:28:07 +05é0",
        "2026-12-17 21:28:07",
        "２０２６-12-17 21:28:07 +0000",
    ] {
        assert_eq!(parse_date(bad), None, "{bad:?}");
    }
    // Written in the server's zone, it reads back to the same instant.
    assert_eq!(parse_date(&format_date(at, FILE_DATE_FORMAT)), Some(at));
}

#[test]
fn uuids_need_valid_hex_and_refuse_signs_and_non_ascii() {
    let uuid = offline_uuid("Steve");
    assert_eq!(parse_uuid(&uuid_text(&uuid)), Some(uuid));
    assert_eq!(parse_uuid(&uuid_text(&uuid).replace('-', "")), Some(uuid));
    for bad in [
        "",
        "not-a-uuid",
        "+0000000-0000-0000-0000-000000000000",
        "+000000000000000000000000000000f",
        "0000000é-0000-0000-0000-000000000000",
        "ééééééééééééééééé",
        "00000000-0000-0000-0000-0000000000000",
    ] {
        assert_eq!(parse_uuid(bad), None, "{bad:?}");
    }
}

#[test]
fn a_damaged_whitelist_starts_empty_and_bad_entries_are_skipped() {
    let dir = temp_dir("skip");
    let good = offline_uuid("Good");
    std::fs::write(dir.join("whitelist.json"), "{ not json").expect("write");
    std::fs::write(
        dir.join("banned-players.json"),
        format!(
            r#"[
              {{"uuid":"0000000é-0000-0000-0000-000000000000","name":"NonAscii"}},
              {{"uuid":"+000000000000000000000000000000f","name":"Signed"}},
              {{"name":"NoUuid"}},
              {{"uuid":"{}"}},
              {{"uuid":"{}","name":"Good","created":"0000-00-00 00:00:00 +0000",
                "expires":"99999999-01-01 00:00:00 +0000"}}
            ]"#,
            uuid_text(&offline_uuid("NoName")),
            uuid_text(&good)
        ),
    )
    .expect("write");
    let access = shared(&dir, false, &[]);
    access.read(|c| {
        assert!(c.whitelist.is_empty());
        assert_eq!(c.bans.len(), 1);
        let ban = &c.bans[0];
        assert_eq!(ban.name, "Good");
        // Unreadable dates fall back like vanilla: created now, permanent.
        assert_eq!(ban.terms.expires, None);
        assert_eq!(ban.terms.source, UNKNOWN_SOURCE);
        assert_eq!(ban.terms.display_reason(), DEFAULT_BAN_REASON);
    });
    assert!(
        access
            .read(|c| c.check(&GameProfile::offline("Good"), HOME))
            .is_some()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_ban_list_stops_the_start_and_stays_as_it_is() {
    let dir = temp_dir("damaged");
    for name in ["banned-players.json", "banned-ips.json"] {
        let path = dir.join(name);
        std::fs::write(&path, "[{} {}]").expect("write");
        let error = AccessControl::load(
            &dir.join("whitelist.json"),
            &dir.join("banned-players.json"),
            &dir.join("banned-ips.json"),
            false,
            false,
            [],
        )
        .expect_err("damaged");
        assert!(error.to_string().contains(name), "{error}");
        assert_eq!(std::fs::read(&path).expect("file"), b"[{} {}]");
        std::fs::remove_file(&path).expect("remove");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn players_match_by_uuid_only() {
    let dir = temp_dir("uuid");
    let listed = GameProfile::offline("Steve");
    let access = shared(&dir, true, &[]);
    assert!(access.whitelist_add(listed.uuid, "Steve").expect("add"));
    assert!(
        access
            .ban_add(offline_uuid("Alex"), "Alex", "Server", None)
            .expect("ban")
    );

    // Same names, other UUIDs (as after a name change, or in online mode).
    let mut impostor = GameProfile::offline("steve");
    impostor.uuid = offline_uuid("someone else");
    assert_eq!(
        access.read(|c| c.check(&impostor, HOME)),
        Some(Refusal::NotWhitelisted)
    );
    let mut renamed = GameProfile::offline("Alex");
    renamed.uuid = offline_uuid("another");
    assert_eq!(
        access.read(|c| c.check(&renamed, HOME)),
        Some(Refusal::NotWhitelisted)
    );
    assert_eq!(access.read(|c| c.check(&listed, HOME)), None);

    // A new name with the same UUID is still listed.
    let mut new_name = GameProfile::offline("Steve2");
    new_name.uuid = listed.uuid;
    assert_eq!(access.read(|c| c.check(&new_name, HOME)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn removing_drops_every_entry_of_the_player() {
    let dir = temp_dir("remove");
    let uuid = offline_uuid("Dup");
    let entry = format!(r#"{{"uuid":"{}","name":"Dup"}}"#, uuid_text(&uuid));
    std::fs::write(dir.join("whitelist.json"), format!("[{entry},{entry}]")).expect("write");
    std::fs::write(
        dir.join("banned-players.json"),
        format!("[{entry},{entry}]"),
    )
    .expect("write");
    let access = shared(&dir, false, &[]);
    assert_eq!(
        access.whitelist_remove(uuid).expect("remove"),
        Some("Dup".to_owned())
    );
    assert_eq!(
        access.ban_remove(uuid).expect("pardon"),
        Some("Dup".to_owned())
    );
    assert_eq!(read_json(&dir.join("whitelist.json")), json!([]));
    assert_eq!(read_json(&dir.join("banned-players.json")), json!([]));
    assert_eq!(access.whitelist_remove(uuid).expect("again"), None);
    assert_eq!(access.ban_remove(uuid).expect("again"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lists_persist_in_the_official_format_and_ops_bypass_the_whitelist() {
    let dir = temp_dir("persist");
    let op = GameProfile::offline("OpUser");
    let guest = GameProfile::offline("Guest");
    let griefer = GameProfile::offline("Griefer");
    let access = shared(&dir, true, &[op.uuid]);
    assert_eq!(access.read(|c| c.check(&op, HOME)), None);
    assert_eq!(
        access.check_login(&guest, HOME),
        Some(r#"{"translate":"multiplayer.disconnect.not_whitelisted"}"#.to_owned())
    );
    assert!(access.whitelist_add(guest.uuid, &guest.name).expect("add"));
    assert!(!access.whitelist_add(guest.uuid, &guest.name).expect("dup"));
    assert_eq!(access.check_login(&guest, HOME), None);

    assert!(
        access
            .ban_add(
                griefer.uuid,
                &griefer.name,
                "Server",
                Some("griefing".to_owned())
            )
            .expect("ban")
    );
    assert!(
        !access
            .ban_add(griefer.uuid, &griefer.name, "Server", None)
            .expect("dup")
    );
    assert_eq!(
        access.check_login(&griefer, HOME),
        Some(
            r#"{"translate":"multiplayer.disconnect.banned.reason","with":["griefing"]}"#
                .to_owned()
        )
    );
    let bans = read_json(&dir.join("banned-players.json"));
    assert_eq!(bans[0]["expires"], "forever");
    assert_eq!(bans[0]["source"], "Server");
    let created = bans[0]["created"].as_str().expect("created");
    assert!(parse_date(created).is_some(), "{created}");

    let reloaded = shared(&dir, true, &[op.uuid]);
    assert_eq!(reloaded.check_login(&guest, HOME), None);
    assert_eq!(
        reloaded.check_login(&griefer, HOME),
        access.check_login(&griefer, HOME)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn timed_bans_expire_and_name_their_end_in_the_message() {
    let dir = temp_dir("timed");
    let past = offline_uuid("Past");
    let future = offline_uuid("Future");
    std::fs::write(
        dir.join("banned-players.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Past","created":"2020-01-01 00:00:00 +0000","source":"Server","expires":"2020-01-02 00:00:00 +0000"}},
               {{"uuid":"{}","name":"Future","created":"2020-01-01 00:00:00 +0000","source":"Server","expires":"2999-01-02 00:00:00 +0000","reason":"cool off"}}]"#,
            uuid_text(&past),
            uuid_text(&future)
        ),
    )
    .expect("write");
    let access = shared(&dir, false, &[]);
    assert_eq!(
        access.check_login(&GameProfile::offline("Past"), HOME),
        None
    );
    let json: Value = serde_json::from_str(
        &access
            .check_login(&GameProfile::offline("Future"), HOME)
            .expect("refused"),
    )
    .expect("json");
    assert_eq!(json["translate"], "multiplayer.disconnect.banned.reason");
    assert_eq!(json["with"][0], "cool off");
    assert_eq!(
        json["extra"][0]["translate"],
        "multiplayer.disconnect.banned.expiration"
    );
    let shown = json["extra"][0]["with"][0].as_str().expect("date");
    assert!(shown.starts_with("2999-01-0"), "{shown}");
    assert!(shown.contains(" at "), "{shown}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refusals_encode_as_network_nbt() {
    let mut expected = vec![TAG_COMPOUND, TAG_STRING, 0, 9];
    expected.extend_from_slice(b"translate");
    expected.extend_from_slice(&[0, 38]);
    expected.extend_from_slice(b"multiplayer.disconnect.not_whitelisted");
    expected.push(TAG_END);
    assert_eq!(
        Refusal::NotWhitelisted.to_network_nbt().expect("nbt"),
        expected
    );

    let banned = Refusal::Banned(Terms::forever(
        Timestamp::now(),
        "Server",
        Some("x".to_owned()),
    ))
    .to_network_nbt()
    .expect("nbt");
    let mut expected = vec![TAG_COMPOUND, TAG_STRING, 0, 9];
    expected.extend_from_slice(b"translate");
    expected.extend_from_slice(&[0, 36]);
    expected.extend_from_slice(b"multiplayer.disconnect.banned.reason");
    expected.extend_from_slice(&[TAG_LIST, 0, 4]);
    expected.extend_from_slice(b"with");
    expected.extend_from_slice(&[TAG_COMPOUND, 0, 0, 0, 1, TAG_STRING, 0, 4]);
    expected.extend_from_slice(b"text");
    expected.extend_from_slice(&[0, 1, b'x', TAG_END, TAG_END]);
    assert_eq!(banned, expected);

    let too_long = Refusal::Banned(Terms::forever(
        Timestamp::now(),
        "Server",
        Some("x".repeat(70_000)),
    ));
    assert!(too_long.to_network_nbt().is_err());
}

#[test]
fn stored_names_find_their_uuid_for_commands() {
    let dir = temp_dir("names");
    let uuid = offline_uuid("someone else");
    let entry = format!(r#"[{{"uuid":"{}","name":"Stored"}}]"#, uuid_text(&uuid));
    std::fs::write(dir.join("whitelist.json"), &entry).expect("write");
    std::fs::write(dir.join("banned-players.json"), &entry).expect("write");
    let access = shared(&dir, false, &[]);
    assert_eq!(access.read(|c| c.whitelisted_uuid("stored")), Some(uuid));
    assert_eq!(access.read(|c| c.banned_uuid("STORED")), Some(uuid));
    assert_eq!(access.read(|c| c.whitelisted_uuid("Other")), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without turns, a change planned before another is written would put the
/// old list back.
#[test]
fn changes_made_at_the_same_time_are_all_kept() {
    let dir = std::env::temp_dir().join(format!("rustmc-access-turns-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let (whitelist, bans) = (dir.join("whitelist.json"), dir.join("banned-players.json"));
    let shared = SharedAccess::new(
        AccessControl::load(
            &whitelist,
            &bans,
            &dir.join("banned-ips.json"),
            false,
            false,
            [],
        )
        .expect("lists"),
    );
    let writers: Vec<_> = (0..4u8)
        .map(|writer| {
            let shared = shared.clone();
            std::thread::spawn(move || {
                for number in 0..8u8 {
                    let name = format!("p{writer}_{number}");
                    let uuid = crate::net::identity::offline_uuid(&name);
                    shared.whitelist_add(uuid, &name).expect("whitelist");
                    shared.ban_add(uuid, &name, "Server", None).expect("ban");
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().expect("writer");
    }
    assert_eq!(shared.read(|access| access.whitelist_names().len()), 32);
    let saved = AccessControl::load(
        &whitelist,
        &bans,
        &dir.join("banned-ips.json"),
        false,
        false,
        [],
    )
    .expect("lists");
    assert_eq!(saved.whitelist_names().len(), 32);
    assert_eq!(saved.active_bans().len(), 32);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The official server was started in each of these zones.
#[test]
fn the_end_of_a_ban_reads_as_on_the_official_server() {
    let at = parse_date("2027-01-05 10:00:00 +0000").expect("date");
    let posix = |rules| TimeZone::posix(rules).expect("zone");
    for (zone, shown) in [
        (TimeZone::UTC, "2027-01-05 at 10:00:00 UTC"),
        (posix("<+0530>-5:30"), "2027-01-05 at 15:30:00 GMT+05:30"),
        (
            posix("EST5EDT,M3.2.0,M11.1.0"),
            "2027-01-05 at 05:00:00 GMT-05:00",
        ),
        (
            posix("GMT0BST,M3.5.0/1,M10.5.0"),
            "2027-01-05 at 10:00:00 GMT",
        ),
    ] {
        assert_eq!(message_date(at, &zone), shown);
    }
}
