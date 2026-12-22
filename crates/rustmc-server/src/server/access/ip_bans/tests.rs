//! Unit tests for address bans, on a file of the official 26.3 server.

use super::super::Refusal;
use super::*;
use crate::net::identity::{GameProfile, offline_uuid};

const OFFICIAL: &str = r#"[
  {"ip": "10.0.0.8", "created": "2026-12-22 19:43:17 +0530", "source": "Server", "expires": "forever", "reason": "being rude"},
  {"ip": "0:0:0:0:0:0:0:5", "created": "2026-12-22 19:43:17 +0530", "source": "Me", "expires": "forever"},
  {"ip": "10.0.0.9", "expires": "2020-01-05 10:00:00 +0530"},
  {"ip": "nonsense"}
]"#;

struct Folder(std::path::PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("rustmc-ip-bans-{}-{next}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).expect("folder");
        Self(folder)
    }

    fn load(&self, whitelist: bool, ops: &[[u8; 16]]) -> SharedAccess {
        let file = |name| self.0.join(name);
        SharedAccess::new(
            AccessControl::load(
                &file("whitelist.json"),
                &file("banned-players.json"),
                &file("banned-ips.json"),
                whitelist,
                false,
                ops.iter().copied(),
            )
            .expect("lists"),
        )
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ip(text: &str) -> IpAddr {
    parse_ip(text).expect("address")
}

#[test]
fn an_official_file_is_read_and_written_the_same_way() {
    let folder = Folder::new();
    std::fs::write(folder.0.join("banned-ips.json"), OFFICIAL).expect("write");
    let access = folder.load(false, &[]);
    let bans = access.read(|c| c.active_ip_bans());
    let shown: Vec<String> = bans.iter().map(|ban| ip_text(ban.ip)).collect();
    assert_eq!(shown, ["10.0.0.8", "0:0:0:0:0:0:0:5"]);

    assert!(access.ban_ip(ip("10.1.1.1"), "Server", None).expect("ban"));
    assert_eq!(
        folder.load(false, &[]).read(|c| c.active_ip_bans()).len(),
        3
    );
    let text = std::fs::read_to_string(folder.0.join("banned-ips.json")).expect("read");
    let list: Vec<Value> = serde_json::from_str(&text).expect("json");
    assert_eq!(list[1]["ip"], "0:0:0:0:0:0:0:5");
    let written: Value = serde_json::from_str(OFFICIAL).expect("json");
    let mut first = list[0].clone();
    let created = first["created"].take();
    assert_eq!(
        super::super::parse_date(created.as_str().expect("date")),
        super::super::parse_date("2026-12-22 19:43:17 +0530"),
        "the same moment, in the zone of this computer"
    );
    let mut official = written[0].clone();
    official["created"].take();
    assert_eq!(first, official);
    assert_eq!(list.last().expect("last").get("reason"), None);
}

#[test]
fn a_ban_holds_until_it_is_lifted() {
    let folder = Folder::new();
    let access = folder.load(false, &[]);
    let (address, player) = (ip("10.0.0.7"), GameProfile::offline("Ann"));
    let refused = || access.read(|c| c.check(&player, address)).is_some();
    assert!(!refused());
    assert!(!access.pardon_ip(address).expect("pardon"));
    assert!(access.ban_ip(address, "Server", None).expect("ban"));
    assert!(!access.ban_ip(address, "Server", None).expect("again"));
    assert!(refused());
    assert!(access.pardon_ip(address).expect("pardon"));
    assert!(!refused());
}

#[test]
fn one_address_has_one_ban_however_it_is_written() {
    let folder = Folder::new();
    let access = folder.load(false, &[]);
    assert!(
        access
            .ban_ip(ip("::ffff:10.0.0.7"), "Server", None)
            .expect("ban")
    );
    let player = GameProfile::offline("Ann");
    for same in ["10.0.0.7", "::ffff:a00:7"] {
        let address: IpAddr = same.parse().expect("address");
        assert!(
            access.read(|c| c.check(&player, address)).is_some(),
            "{same}"
        );
    }
    for bad in [
        "",
        "1.2.3",
        "999.1.1.1",
        "Ann",
        "10.0.0.7/8",
        "10.0.0.7:25565",
    ] {
        assert_eq!(parse_ip(bad), None, "{bad}");
    }
}

/// Name first, then whitelist, then address, and operators are not spared.
#[test]
fn the_checks_come_in_the_official_order() {
    let folder = Folder::new();
    let op = offline_uuid("Gil");
    let access = folder.load(true, &[op]);
    let address = ip("10.0.0.7");
    access.ban_ip(address, "Server", None).expect("ban");
    access
        .ban_add(offline_uuid("Eve"), "Eve", "Server", None)
        .expect("ban");
    let check = |name| access.read(|c| c.check(&GameProfile::offline(name), address));
    assert!(matches!(check("Eve"), Some(Refusal::Banned(_))));
    assert_eq!(check("Lea"), Some(Refusal::NotWhitelisted));
    assert!(matches!(check("Gil"), Some(Refusal::BannedIp(_))));
}

#[test]
fn the_message_is_the_official_one() {
    let terms = |reason: Option<&str>| {
        Refusal::BannedIp(Terms::forever(
            Timestamp::now(),
            "Server",
            reason.map(str::to_owned),
        ))
    };
    assert_eq!(
        terms(Some("loud music")).to_json(),
        r#"{"translate":"multiplayer.disconnect.banned_ip.reason","with":["loud music"]}"#
    );
    assert_eq!(
        terms(None).to_json(),
        r#"{"translate":"multiplayer.disconnect.banned_ip.reason","with":[{"translate":"multiplayer.disconnect.banned.reason.default"}]}"#
    );
}
