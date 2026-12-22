//! End-to-end loopback tests for `whitelist.json`, `banned-players.json`,
//! login disconnects, op whitelist bypass, and `/whitelist`, `/ban`, `/pardon`,
//! `/banlist` commands.
//!
//! Why: a banned player must stay out also when the ban comes while they join.

use super::*;
use crate::net::identity::uuid_text;

fn send_command(client: &mut Client, command: &str) {
    let mut body = Vec::new();
    put_string(command, &mut body);
    client.send(play::serverbound::CHAT_COMMAND, &body);
}

fn next_system_chat(client: &mut Client) -> String {
    loop {
        let packet = client.receive();
        if packet.id == play::clientbound::SYSTEM_CHAT && !says_that_player(&packet, "", "") {
            // NBT TAG_String (0x08) + u16 length + UTF-8 bytes + overlay bool
            assert_eq!(packet.body.first().copied(), Some(0x08));
            let len = u16::from_be_bytes([packet.body[1], packet.body[2]]) as usize;
            return String::from_utf8(packet.body[3..3 + len].to_vec()).expect("utf8");
        }
    }
}

/// Attempts offline login and returns either `Ok(())` on `LOGIN_FINISHED` or
/// `Err(disconnect_json)` on `LOGIN_DISCONNECT`.
fn try_login(address: SocketAddr, name: &str) -> Result<(), String> {
    let mut client = Client::connect(address);
    let mut hs = Vec::new();
    put_varint(PROTOCOL as u32, &mut hs);
    put_string("localhost", &mut hs);
    hs.extend(25565u16.to_be_bytes());
    put_varint(intent::LOGIN, &mut hs);
    client.send(handshake::serverbound::INTENTION, &hs);

    let mut hello = Vec::new();
    put_string(name, &mut hello);
    hello.extend(offline_uuid(name));
    client.send(login::serverbound::HELLO, &hello);

    loop {
        let packet = client.receive();
        match packet.id {
            login::clientbound::SET_COMPRESSION => {
                let (threshold, _) = read_varint(&packet.body)
                    .expect("varint")
                    .expect("threshold");
                client.decoder.enable_compression(threshold as usize);
                client.encoder.enable_compression(threshold as usize);
            }
            login::clientbound::LOGIN_FINISHED => return Ok(()),
            login::clientbound::LOGIN_DISCONNECT => {
                let (json, _) = read_string(&packet.body, 4096).expect("disconnect json");
                return Err(json.to_owned());
            }
            other => panic!("unexpected login packet {other}"),
        }
    }
}

#[test]
fn whitelist_and_bans_enforce_logins_kick_online_players_and_persist() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    // Pre-populate Admin as level-4 operator so Admin can run level-3 access commands.
    let admin_uuid = offline_uuid("Admin");
    std::fs::write(
        dir.join("ops.json"),
        serde_json::json!([{
            "uuid": uuid_text(&admin_uuid),
            "name": "Admin",
            "level": 4,
            "bypassesPlayerLimit": false
        }])
        .to_string(),
    )
    .expect("ops.json");

    let server = start_in(&dir, false, None);
    let mut admin = join_playing(server.address, "Admin");
    receive_until(&mut admin, play::clientbound::CHUNK_BATCH_FINISHED);

    // 1. Whitelist commands & login enforcement + op bypass.
    send_command(&mut admin, "whitelist list");
    assert_eq!(
        next_system_chat(&mut admin),
        "There are no whitelisted players"
    );

    send_command(&mut admin, "whitelist on");
    assert_eq!(next_system_chat(&mut admin), "Whitelist is now turned on");
    assert_eq!(
        next_system_chat(&mut admin),
        "This lasts until the server stops. Set `whitelist = true` in its configuration file to keep it"
    );

    send_command(&mut admin, "whitelist on");
    assert_eq!(
        next_system_chat(&mut admin),
        "Whitelist is already turned on"
    );

    assert_eq!(
        try_login(server.address, "Guest"),
        Err(r#"{"translate":"multiplayer.disconnect.not_whitelisted"}"#.to_owned())
    );

    // Add Guest to whitelist -> login succeeds and whitelist.json is written.
    send_command(&mut admin, "whitelist add Guest");
    assert_eq!(next_system_chat(&mut admin), "Added Guest to the whitelist");
    send_command(&mut admin, "whitelist list");
    assert_eq!(
        next_system_chat(&mut admin),
        "There are 1 whitelisted player(s): Guest"
    );
    assert!(try_login(server.address, "Guest").is_ok());
    let wl_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("whitelist.json")).expect("wl"))
            .expect("json");
    assert_eq!(wl_json[0]["name"], "Guest");
    assert_eq!(wl_json[0]["uuid"], uuid_text(&offline_uuid("Guest")));

    // Remove Guest and turn off whitelist.
    send_command(&mut admin, "whitelist remove Guest");
    assert_eq!(
        next_system_chat(&mut admin),
        "Removed Guest from the whitelist"
    );
    send_command(&mut admin, "whitelist reload");
    assert_eq!(next_system_chat(&mut admin), "Reloaded the whitelist");
    send_command(&mut admin, "whitelist off");
    assert_eq!(next_system_chat(&mut admin), "Whitelist is now turned off");
    assert_eq!(
        next_system_chat(&mut admin),
        "This lasts until the server stops. Set `whitelist = false` in its configuration file to keep it"
    );

    // 2. Ban online player -> kicked immediately and blocked on reconnect with 26.3 JSON.
    let mut guest = join_playing(server.address, "Guest");
    receive_until(&mut guest, play::clientbound::CHUNK_BATCH_FINISHED);

    send_command(&mut admin, "banlist");
    assert_eq!(next_system_chat(&mut admin), "There are no bans");

    send_command(&mut admin, "ban Guest griefing the spawn");
    assert_eq!(
        next_system_chat(&mut admin),
        "Banned Guest: griefing the spawn"
    );
    let kick = receive_until(&mut guest, play::clientbound::DISCONNECT);
    assert_eq!(kick.id, play::clientbound::DISCONNECT);
    drop(guest);

    assert_eq!(
        try_login(server.address, "Guest"),
        Err(
            r#"{"translate":"multiplayer.disconnect.banned.reason","with":["griefing the spawn"]}"#
                .to_owned()
        )
    );

    // Ban another offline player with default reason.
    send_command(&mut admin, "ban Grief2");
    assert_eq!(
        next_system_chat(&mut admin),
        "Banned Grief2: Banned by an operator."
    );
    assert_eq!(
        try_login(server.address, "Grief2"),
        Err(r#"{"translate":"multiplayer.disconnect.banned.reason","with":[{"translate":"multiplayer.disconnect.banned.reason.default"}]}"#.to_owned())
    );

    send_command(&mut admin, "banlist players");
    assert_eq!(next_system_chat(&mut admin), "There are 2 ban(s):");
    assert_eq!(
        next_system_chat(&mut admin),
        "Guest was banned by Admin: griefing the spawn"
    );
    assert_eq!(
        next_system_chat(&mut admin),
        "Grief2 was banned by Admin: Banned by an operator."
    );

    let bans_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("banned-players.json")).expect("bans"),
    )
    .expect("json");
    assert_eq!(bans_json.as_array().expect("array").len(), 2);
    assert_eq!(bans_json[0]["source"], "Admin");
    assert_eq!(bans_json[0]["expires"], "forever");
    assert_eq!(bans_json[0]["reason"], "griefing the spawn");
    assert!(bans_json[1].get("reason").is_none());

    // Pardon Guest -> login allowed again.
    send_command(&mut admin, "pardon Guest");
    assert_eq!(next_system_chat(&mut admin), "Unbanned Guest");
    send_command(&mut admin, "pardon Guest");
    assert_eq!(
        next_system_chat(&mut admin),
        "Nothing changed. The player isn't banned"
    );
    assert!(try_login(server.address, "Guest").is_ok());

    drop(admin);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The replies and messages the official 26.3 server gave for the same steps.
#[test]
fn an_address_ban_reaches_everybody_who_plays_from_it() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = uuid_text(&offline_uuid("Admin"));
    let ops =
        format!(r#"[{{"uuid":"{uuid}","name":"Admin","level":4,"bypassesPlayerLimit":false}}]"#);
    std::fs::write(dir.join("ops.json"), ops).expect("ops");
    let server = start_in(&dir, false, None);
    let mut admin = join_playing(server.address, "Admin");
    receive_until(&mut admin, play::clientbound::CHUNK_BATCH_FINISHED);
    let mut ask = |command: &str, replies: &[&str]| {
        send_command(&mut admin, command);
        for reply in replies {
            assert_eq!(next_system_chat(&mut admin), *reply, "{command}");
        }
    };
    ask(
        "ban-ip 10.0.0.7",
        &["Banned IP 10.0.0.7: Banned by an operator."],
    );
    ask(
        "ban-ip 10.0.0.7 again",
        &["Nothing changed. That IP is already banned"],
    );
    ask("ban-ip Nobody", &["Invalid IP address or unknown player"]);
    ask(
        "ban-ip 999.1.1.1",
        &["Invalid IP address or unknown player"],
    );
    ask(
        "banlist",
        &[
            "There are 1 ban(s):",
            "10.0.0.7 was banned by Admin: Banned by an operator.",
        ],
    );
    ask("banlist players", &["There are no bans"]);
    ask("pardon-ip nope", &["Invalid IP address"]);
    ask(
        "pardon-ip 10.0.0.9",
        &["Nothing changed. That IP isn't banned"],
    );
    ask("pardon-ip 10.0.0.7", &["Unbanned IP 10.0.0.7"]);

    let mut guest = join_playing(server.address, "Guest");
    receive_until(&mut guest, play::clientbound::CHUNK_BATCH_FINISHED);
    send_command(&mut guest, "ban-ip 10.0.0.8");
    while next_system_chat(&mut guest).contains("joined") {}
    send_command(&mut admin, "ban-ip Guest loud music");
    let mut told = Vec::new();
    while told.len() < 2 {
        let line = next_system_chat(&mut admin);
        if line.contains("ban") || line.contains("Ban") {
            told.push(line);
        }
    }
    assert_eq!(told[0], "Banned IP 127.0.0.1: loud music");
    assert!(
        told[1].starts_with("This ban affects 2 player(s): "),
        "{told:?}"
    );
    receive_until(&mut admin, play::clientbound::DISCONNECT);
    receive_until(&mut guest, play::clientbound::DISCONNECT);
    let refused =
        r#"{"translate":"multiplayer.disconnect.banned_ip.reason","with":["loud music"]}"#;
    for name in ["Admin", "Guest", "Stranger"] {
        assert_eq!(try_login(server.address, name), Err(refused.to_owned()));
    }
    let file = std::fs::read_to_string(dir.join("banned-ips.json")).expect("file");
    let bans: serde_json::Value = serde_json::from_str(&file).expect("json");
    assert_eq!(
        bans.as_array().expect("list").len(),
        1,
        "a guest cannot ban"
    );
    assert_eq!(bans[0]["ip"], "127.0.0.1");
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Logs `name` in and stops at the end of configuration, before the join.
fn configure_until_finish(address: SocketAddr, name: &str) -> Client {
    let mut client = Client::connect(address);
    client.handshake(intent::LOGIN);
    client.hello(name);
    let compression = client.receive();
    assert_eq!(compression.id, login::clientbound::SET_COMPRESSION);
    let (threshold, _) = read_varint(&compression.body)
        .expect("varint")
        .expect("threshold");
    client.encoder.enable_compression(threshold as usize);
    client.decoder.enable_compression(threshold as usize);
    assert_eq!(client.receive().id, login::clientbound::LOGIN_FINISHED);
    client.send(login::serverbound::LOGIN_ACKNOWLEDGED, &[]);
    assert_eq!(
        client.receive().id,
        configuration::clientbound::SELECT_KNOWN_PACKS
    );
    client.send(
        configuration::serverbound::SELECT_KNOWN_PACKS,
        &known_packs().body,
    );
    while client.receive().id != configuration::clientbound::FINISH_CONFIGURATION {}
    client
}

/// Writes `ops.json` in `dir` making `name` a level-4 operator.
fn make_operator(dir: &std::path::Path, name: &str) {
    std::fs::write(
        dir.join("ops.json"),
        serde_json::json!([{
            "uuid": uuid_text(&offline_uuid(name)),
            "name": name,
            "level": 4,
            "bypassesPlayerLimit": false
        }])
        .to_string(),
    )
    .expect("ops.json");
}

#[test]
fn a_ban_while_configuring_refuses_the_join() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    make_operator(&dir, "Admin");
    let server = start_in(&dir, false, None);
    let mut admin = join_playing(server.address, "Admin");
    receive_until(&mut admin, play::clientbound::CHUNK_BATCH_FINISHED);

    // Victim passes the login check, then is banned before joining.
    let mut victim = configure_until_finish(server.address, "Victim");
    send_command(&mut admin, "ban Victim");
    assert_eq!(
        next_system_chat(&mut admin),
        "Banned Victim: Banned by an operator."
    );
    victim.send(configuration::serverbound::FINISH_CONFIGURATION, &[]);
    let refused = victim.receive();
    assert_eq!(refused.id, play::clientbound::DISCONNECT);
    let expected = super::super::access::Refusal::Banned(crate::server::access::Terms {
        created: jiff::Timestamp::now(),
        source: "Admin".to_owned(),
        expires: None,
        reason: None,
    })
    .to_network_nbt()
    .expect("nbt");
    assert_eq!(refused.body, expected);

    drop(admin);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn whitelist_on_and_off_are_saved_in_server_properties() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    make_operator(&dir, "Admin");
    let properties = dir.join("server.properties");
    std::fs::write(&properties, "# panel\nwhite-list=false\nmotd=test\n").expect("properties");
    let server = start_in_with(&dir, false, None, |config| {
        config.properties_file = Some(properties.clone());
    });
    let mut admin = join_playing(server.address, "Admin");
    receive_until(&mut admin, play::clientbound::CHUNK_BATCH_FINISHED);

    send_command(&mut admin, "whitelist on");
    assert_eq!(next_system_chat(&mut admin), "Whitelist is now turned on");
    assert_eq!(
        std::fs::read_to_string(&properties).expect("read"),
        "# panel\nwhite-list=true\nmotd=test\n"
    );
    send_command(&mut admin, "whitelist off");
    assert_eq!(next_system_chat(&mut admin), "Whitelist is now turned off");
    assert_eq!(
        std::fs::read_to_string(&properties).expect("read"),
        "# panel\nwhite-list=false\nmotd=test\n"
    );

    drop(admin);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_whitelist_switch_that_cannot_be_saved_says_so() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    make_operator(&dir, "Admin");
    let server = start_in_with(&dir, false, None, |config| {
        // A folder cannot be read or replaced as a file.
        config.properties_file = Some(dir.clone());
    });
    let mut admin = join_playing(server.address, "Admin");
    receive_until(&mut admin, play::clientbound::CHUNK_BATCH_FINISHED);
    send_command(&mut admin, "whitelist on");
    assert_eq!(next_system_chat(&mut admin), "Whitelist is now turned on");
    assert_eq!(
        next_system_chat(&mut admin),
        "This lasts until the server stops: server.properties could not be saved"
    );
    drop(admin);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
