//! Bans of IP addresses: `banned-ips.json`.
//!
//! Why: a banned player can come back under another name, but rarely from
//! another address.
//! Done: reading and writing the official file, adding and removing bans, and
//! how addresses are written there.
//!
//! Sources: file, order of the checks and messages measured on the official
//! Java 26.3 server (docs/provenance/whitelist-and-bans.md).

use std::net::{IpAddr, Ipv6Addr};

use jiff::Timestamp;
use serde_json::{Map, Value};

use super::{AccessControl, AccessError, SharedAccess, Terms, lists::write_list};

/// Vanilla's default address-ban file name.
pub const DEFAULT_BANNED_IPS_FILE: &str = "banned-ips.json";

/// One entry in `banned-ips.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpBanEntry {
    pub ip: IpAddr,
    pub terms: Terms,
}

/// Reads an address as people type it. One of version 4 that is wrapped in
/// version 6 is the same address.
pub fn parse_ip(text: &str) -> Option<IpAddr> {
    text.parse().ok().map(|ip: IpAddr| ip.to_canonical())
}

/// The address as the official server writes it: version 6 in full, without
/// the short form `::`.
pub fn ip_text(ip: IpAddr) -> String {
    let groups = |ip: Ipv6Addr| ip.segments().map(|group| format!("{group:x}")).join(":");
    match ip {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => groups(ip),
    }
}

pub(super) fn parse_entry(entry: &Value) -> Result<IpBanEntry, &'static str> {
    let ip = entry
        .get("ip")
        .and_then(Value::as_str)
        .ok_or("no ip")
        .and_then(|text| parse_ip(text).ok_or("invalid ip"))?;
    let terms = Terms::parse(entry);
    Ok(IpBanEntry { ip, terms })
}

fn save(path: &std::path::Path, entries: &[IpBanEntry]) -> Result<(), AccessError> {
    let list: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let mut object = Map::new();
            object.insert("ip".to_owned(), Value::String(ip_text(entry.ip)));
            entry.terms.write(&mut object);
            Value::Object(object)
        })
        .collect();
    write_list(path, &list, parse_entry)
}

impl AccessControl {
    /// Active (non-expired) address bans.
    pub fn active_ip_bans(&self) -> Vec<IpBanEntry> {
        let now = Timestamp::now();
        self.ip_bans
            .iter()
            .filter(|ban| !ban.terms.is_expired(now))
            .cloned()
            .collect()
    }

    pub(super) fn find_active_ip_ban(&self, ip: IpAddr, now: Timestamp) -> Option<&IpBanEntry> {
        let ip = ip.to_canonical();
        self.ip_bans
            .iter()
            .find(|ban| ban.ip == ip && !ban.terms.is_expired(now))
    }
}

impl SharedAccess {
    /// Bans an address for good and saves the file; `false` if it is banned.
    pub fn ban_ip(
        &self,
        ip: IpAddr,
        source: &str,
        reason: Option<String>,
    ) -> Result<bool, AccessError> {
        let now = Timestamp::now();
        let _turn = self.change_lock();
        let plan = self.read(|c| {
            if c.find_active_ip_ban(ip, now).is_some() {
                return None;
            }
            // An expired ban of the same address gives way to the new one.
            let mut next: Vec<_> = c.ip_bans.iter().filter(|e| e.ip != ip).cloned().collect();
            let terms = Terms::forever(now, source, reason);
            next.push(IpBanEntry { ip, terms });
            Some((c.ip_bans_path.clone(), next))
        });
        let Some((path, next)) = plan else {
            return Ok(false);
        };
        save(&path, &next)?;
        self.write(|c| c.ip_bans = next);
        Ok(true)
    }

    /// Lifts the ban of an address; `false` if there was none.
    pub fn pardon_ip(&self, ip: IpAddr) -> Result<bool, AccessError> {
        let now = Timestamp::now();
        let _turn = self.change_lock();
        let plan = self.read(|c| {
            c.find_active_ip_ban(ip, now)?;
            let next: Vec<_> = c.ip_bans.iter().filter(|e| e.ip != ip).cloned().collect();
            Some((c.ip_bans_path.clone(), next))
        });
        let Some((path, next)) = plan else {
            return Ok(false);
        };
        save(&path, &next)?;
        self.write(|c| c.ip_bans = next);
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
