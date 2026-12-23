//! End-to-end tests of the playable server over real loopback sockets, with
//! a minimal client written from the same protocol facts.
//!
//! Why: parts that work alone can still fail together; these tests run the
//! server a player would join.

mod access;
mod animals;
mod appearance;
mod chat;
mod chests;
mod crafting_table;
mod digging;
mod eating;
mod fluids;
mod furnaces;
mod hunger;
mod inventory;
mod monsters;
mod placement;
mod signs;
mod ticks;
mod use_block;
mod xp;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

use rsa::pkcs8::DecodePublicKey;

use super::*;
use crate::discovery_java::PROTOCOL;
use crate::java_packets::{configuration, handshake, intent, login, play, status};
use crate::java_wire::{put_string, put_varint, read_string, read_varint};
use crate::net::configuration::known_packs;
use crate::net::framing::{FrameDecoder, FrameEncoder, Packet};
use crate::net::identity::{GameProfile, offline_uuid};
use crate::net::session_server::VerifyError;
use crate::protocol::chat::ChatComponent;

const MANIFEST: &str = r#"version = "26.3"
[registries]
"minecraft:dimension_type" = ["minecraft:overworld"]
"minecraft:worldgen/biome" = ["minecraft:plains"]
"minecraft:damage_type" = ["minecraft:generic"]
"minecraft:chat_type" = ["minecraft:chat", "minecraft:say_command"]
"minecraft:world_clock" = ["minecraft:overworld"]
"minecraft:enchantment" = ["minecraft:sharpness"]
"#;

/// A provisioned-format registry table with exactly the default-terrain
/// block states and biomes.
fn registry_table() -> String {
    let states = crate::server::world::flat::state_ids();
    let biomes = crate::server::world::flat::biome_ids();
    serde_json::json!({
        "version": crate::chunk_adapter::SUPPORTED_VERSION,
        "protocol": crate::chunk_adapter::SUPPORTED_PROTOCOL,
        "block_state_count": states.len(),
        "block_states": states,
        "biome_count": biomes.len(),
        "biomes": biomes,
    })
    .to_string()
}

/// A minimal `registries.json` report: the registries the server loads, with
/// a few items whose names match default-terrain blocks.
const REGISTRIES_REPORT: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 },
        "minecraft:dirt": { "protocol_id": 28 },
        "minecraft:cobblestone": { "protocol_id": 35 },
        "minecraft:diamond_sword": { "protocol_id": 1050 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 },
        "minecraft:damage": { "protocol_id": 3 },
        "minecraft:custom_name": { "protocol_id": 6 },
        "minecraft:enchantments": { "protocol_id": 13 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } }
}"#;

/// Players join test servers in Creative so they can place and break blocks
/// without survival rules.
fn game_mode_for_tests() -> crate::server::join::GameMode {
    crate::server::join::GameMode::Creative
}

/// A started server and the means to stop it.
struct TestServer {
    address: SocketAddr,
    shutdown: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<Result<(), ServerError>>>,
    /// Removed when the server is dropped, after it stopped.
    dir: Option<TempDir>,
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Chunks per tick a test client asks for in `chunk_batch_received`.
const CHUNK_BATCH_RATE: f32 = 64.0;

/// Answers the packets a real client must answer: keep-alives, and chunk
/// batches (without the acknowledgement the server stops sending chunks).
fn answer_like_a_client(client: &mut Client, packet: &Packet) {
    match packet.id {
        play::clientbound::KEEP_ALIVE => client.send(play::serverbound::KEEP_ALIVE, &packet.body),
        play::clientbound::CHUNK_BATCH_FINISHED => client.send(
            play::serverbound::CHUNK_BATCH_RECEIVED,
            &CHUNK_BATCH_RATE.to_be_bytes(),
        ),
        _ => {}
    }
}

/// Multiplier for the fixed waits in the end-to-end tests. Slow CI runners set
/// `RUSTMC_TEST_TIME_SCALE`; it is 1 everywhere else.
fn time_scale() -> f64 {
    std::env::var("RUSTMC_TEST_TIME_SCALE")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|scale| scale.is_finite() && *scale >= 1.0)
        .unwrap_or(1.0)
}

fn temp_dir() -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "rustmc-server-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn start(online_mode: bool, verifier: Option<Arc<dyn SessionVerifier>>) -> TestServer {
    let dir = temp_dir();
    let mut server = start_in(&dir, online_mode, verifier);
    server.dir = Some(TempDir(dir));
    server
}

/// Starts a server whose world lives in `dir`; the caller owns `dir`.
fn start_in(
    dir: &std::path::Path,
    online_mode: bool,
    verifier: Option<Arc<dyn SessionVerifier>>,
) -> TestServer {
    start_in_with(dir, online_mode, verifier, |_| {})
}

/// Like [`start_in`], letting `configure` change the settings last.
fn start_in_with(
    dir: &std::path::Path,
    online_mode: bool,
    verifier: Option<Arc<dyn SessionVerifier>>,
    configure: impl FnOnce(&mut ServerConfig),
) -> TestServer {
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, registry_table()).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, REGISTRIES_REPORT).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for (item, size) in [
        ("stone", 64),
        ("dirt", 64),
        ("cobblestone", 64),
        ("diamond_sword", 1),
    ] {
        std::fs::write(
            items.join(format!("{item}.json")),
            format!(r#"{{"components":{{"minecraft:max_stack_size":{size}}}}}"#),
        )
        .expect("item");
    }
    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.ops_file = dir.join("ops.json");
    // Nobody answers there, so a test never asks the real service.
    config.profile_server = "http://127.0.0.1:9".to_owned();
    // Tests send commands faster than a person could.
    config.chat_spam_threshold_seconds = 0;
    config.command_spam_threshold_seconds = 0;
    config.whitelist_file = dir.join("whitelist.json");
    config.banned_players_file = dir.join("banned-players.json");
    config.banned_ips_file = dir.join("banned-ips.json");
    // Every default-terrain block drops one cobblestone, so a test can mine
    // whatever lies under it.
    let loot = dir.join("data/minecraft/loot_table/blocks");
    std::fs::create_dir_all(&loot).expect("loot");
    for block in [
        "stone",
        "dirt",
        "grass_block",
        "sand",
        "gravel",
        "sandstone",
        "snow_block",
    ] {
        std::fs::write(
            loot.join(format!("{block}.json")),
            r#"{"type":"minecraft:block","pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:cobblestone"}]}]}"#,
        )
        .expect("loot table");
    }
    config.loot_data = dir.join("data");
    config.game_mode = game_mode_for_tests();
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = online_mode;
    config.max_players = 2;
    config.motd = "test".to_owned();
    configure(&mut config);
    let shutdown = Arc::new(AtomicBool::new(false));
    let (bound_tx, bound_rx) = mpsc::channel();
    let thread = {
        let shutdown = Arc::clone(&shutdown);
        thread::spawn(move || {
            run(config, shutdown, verifier, move |address| {
                let _ = bound_tx.send(address);
            })
        })
    };
    let address = bound_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("server bound");
    TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: None,
    }
}

/// The client side of one connection.
struct Client {
    stream: TcpStream,
    encoder: FrameEncoder,
    decoder: FrameDecoder,
    /// Body of the last Synchronize Player Position received.
    last_teleport: Option<Vec<u8>>,
}

impl Client {
    fn connect(address: SocketAddr) -> Self {
        let stream = TcpStream::connect(address).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("timeout");
        Self {
            stream,
            encoder: FrameEncoder::new(),
            decoder: FrameDecoder::new(1 << 21),
            last_teleport: None,
        }
    }

    fn send(&mut self, id: u32, body: &[u8]) {
        let mut wire = Vec::new();
        self.encoder.encode(id, body, &mut wire).expect("encode");
        self.stream.write_all(&wire).expect("write");
    }

    fn receive(&mut self) -> Packet {
        loop {
            if let Some(packet) = self.decoder.next_packet().expect("decode") {
                return packet;
            }
            let mut buffer = [0u8; 4096];
            let read = self.stream.read(&mut buffer).expect("read");
            assert!(read > 0, "server closed the connection");
            self.decoder.push(&buffer[..read]).expect("push");
        }
    }

    fn handshake(&mut self, next: u32) {
        let mut body = Vec::new();
        put_varint(PROTOCOL as u32, &mut body);
        put_string("localhost", &mut body);
        body.extend_from_slice(&25565u16.to_be_bytes());
        put_varint(next, &mut body);
        self.send(handshake::serverbound::INTENTION, &body);
    }

    fn hello(&mut self, name: &str) {
        let mut body = Vec::new();
        put_string(name, &mut body);
        body.extend_from_slice(&[0; 16]);
        self.send(login::serverbound::HELLO, &body);
    }

    /// From Set Compression to the first play teleport; returns Login Success.
    fn finish_login(&mut self) -> Packet {
        let compression = self.receive();
        assert_eq!(compression.id, login::clientbound::SET_COMPRESSION);
        let (threshold, _) = read_varint(&compression.body).unwrap().unwrap();
        self.encoder.enable_compression(threshold as usize);
        self.decoder.enable_compression(threshold as usize);
        let success = self.receive();
        assert_eq!(success.id, login::clientbound::LOGIN_FINISHED);
        self.send(login::serverbound::LOGIN_ACKNOWLEDGED, &[]);
        assert_eq!(
            self.receive().id,
            configuration::clientbound::SELECT_KNOWN_PACKS
        );
        self.send(
            configuration::serverbound::SELECT_KNOWN_PACKS,
            &known_packs().body,
        );
        while self.receive().id != configuration::clientbound::FINISH_CONFIGURATION {}
        self.send(configuration::serverbound::FINISH_CONFIGURATION, &[]);
        let mut ids = Vec::new();
        loop {
            let packet = self.receive();
            ids.push(packet.id);
            if packet.id == play::clientbound::PLAYER_POSITION {
                self.last_teleport = Some(packet.body);
                break;
            }
        }
        assert_eq!(ids[0], play::clientbound::LOGIN);
        success
    }

    fn status_online(address: SocketAddr) -> u64 {
        let mut client = Self::connect(address);
        client.handshake(intent::STATUS);
        client.send(status::serverbound::STATUS_REQUEST, &[]);
        let response = client.receive();
        let (text, _) = read_string(&response.body, 1 << 15).expect("json");
        let json: serde_json::Value = serde_json::from_str(text).expect("json");
        json["players"]["online"].as_u64().expect("online")
    }
}

fn wait_for_online(address: SocketAddr, expected: u64) {
    for _ in 0..100 {
        if Client::status_online(address) == expected {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("online count never reached {expected}");
}

#[test]
fn offline_player_joins_and_leaving_frees_the_slot() {
    let server = start(false, None);
    let mut client = Client::connect(server.address);
    client.handshake(intent::LOGIN);
    client.hello("Steve");
    let success = client.finish_login();
    assert_eq!(success.body[..16], offline_uuid("Steve"));
    wait_for_online(server.address, 1);
    drop(client);
    wait_for_online(server.address, 0);
}

#[test]
fn second_login_with_the_same_name_replaces_the_first() {
    let server = start(false, None);
    let mut first = Client::connect(server.address);
    first.handshake(intent::LOGIN);
    first.hello("Alex");
    first.finish_login();
    let mut second = Client::connect(server.address);
    second.handshake(intent::LOGIN);
    second.hello("Alex");
    second.finish_login();
    let mut kicked = false;
    for _ in 0..20 {
        if first.receive().id == play::clientbound::DISCONNECT {
            kicked = true;
            break;
        }
    }
    assert!(kicked, "the first session receives Disconnect");
    wait_for_online(server.address, 1);
}

struct AcceptingVerifier {
    asked: Mutex<Option<String>>,
}

impl SessionVerifier for AcceptingVerifier {
    fn has_joined(&self, name: &str, hash: &str) -> Result<Option<GameProfile>, VerifyError> {
        *self.asked.lock().expect("lock") = Some(hash.to_owned());
        Ok(Some(GameProfile {
            uuid: [7; 16],
            name: name.to_owned(),
            properties: Vec::new(),
        }))
    }

    fn account_named(&self, _name: &str) -> Result<Option<GameProfile>, VerifyError> {
        Ok(None)
    }
}

#[test]
fn online_player_joins_over_an_encrypted_connection() {
    let verifier = Arc::new(AcceptingVerifier {
        asked: Mutex::new(None),
    });
    let server = start(true, Some(verifier.clone()));
    let mut client = Client::connect(server.address);
    client.handshake(intent::LOGIN);
    client.hello("Notch");
    let request = client.receive();
    assert_eq!(request.id, login::clientbound::HELLO);
    let (_, rest) = read_string(&request.body, 20).expect("server id");
    let (key_len, n) = read_varint(rest).unwrap().unwrap();
    let key_der = &rest[n..n + key_len as usize];
    let rest = &rest[n + key_len as usize..];
    let (token_len, n) = read_varint(rest).unwrap().unwrap();
    let token = rest[n..n + token_len as usize].to_vec();
    let public = rsa::PublicKey::from_public_key_der(key_der).expect("server key");
    let secret = crate::net::crypto::test_secret();
    let mut body = Vec::new();
    for plain in [&secret[..], &token[..]] {
        let encrypted = public.pkcs1v15_encrypt(plain).expect("encrypt");
        put_varint(encrypted.len() as u32, &mut body);
        body.extend_from_slice(&encrypted);
    }
    client.send(login::serverbound::KEY, &body);
    client.encoder.enable_encryption(&secret);
    client.decoder.enable_encryption(&secret);
    let success = client.finish_login();
    assert_eq!(success.body[..16], [7; 16], "the verified profile");
    let hash = verifier.asked.lock().expect("lock").clone();
    assert_eq!(
        hash,
        Some(crate::net::crypto::server_hash(&[&secret, key_der]))
    );
}

#[test]
fn a_full_server_refuses_further_logins() {
    let server = start(false, None);
    let mut players = Vec::new();
    for name in ["One", "Two"] {
        let mut client = Client::connect(server.address);
        client.handshake(intent::LOGIN);
        client.hello(name);
        client.finish_login();
        players.push(client);
    }
    wait_for_online(server.address, 2);
    let mut third = Client::connect(server.address);
    third.handshake(intent::LOGIN);
    third.hello("Three");
    assert_eq!(third.receive().id, login::clientbound::LOGIN_DISCONNECT);
}

#[test]
fn joined_players_receive_terrain_and_walking_moves_the_view() {
    let server = start(false, None);
    let mut client = Client::connect(server.address);
    client.handshake(intent::LOGIN);
    client.hello("Walker");
    client.finish_login();
    let mut chunks = Vec::new();
    loop {
        let packet = client.receive();
        if packet.id == play::clientbound::LEVEL_CHUNK_WITH_LIGHT {
            chunks.push((
                i32::from_be_bytes(packet.body[0..4].try_into().expect("x")),
                i32::from_be_bytes(packet.body[4..8].try_into().expect("z")),
            ));
        }
        if packet.id == play::clientbound::CHUNK_BATCH_FINISHED {
            break;
        }
    }
    assert!(
        chunks.contains(&(0, 0)),
        "the spawn chunk comes first: {chunks:?}"
    );
    client.send(
        play::serverbound::CHUNK_BATCH_RECEIVED,
        &25.0f32.to_be_bytes(),
    );
    client.send(play::serverbound::ACCEPT_TELEPORTATION, &[1]);
    let spawn = spawn_position(&mut client);
    walk_to(&mut client, spawn, [400.5, 120.0, 0.5]);
    let mut saw_center = false;
    let mut saw_forget = false;
    for _ in 0..2_000 {
        let packet = client.receive();
        match packet.id {
            play::clientbound::SET_CHUNK_CACHE_CENTER => {
                saw_center = true;
            }
            play::clientbound::FORGET_LEVEL_CHUNK => saw_forget = true,
            play::clientbound::CHUNK_BATCH_FINISHED => client.send(
                play::serverbound::CHUNK_BATCH_RECEIVED,
                &25.0f32.to_be_bytes(),
            ),
            _ => {}
        }
        if saw_center && saw_forget {
            break;
        }
    }
    assert!(saw_center && saw_forget, "moving recentres and forgets");
}

/// Ends a tick of the client, and waits so long that the next move comes in
/// another tick of the server.
fn end_tick(client: &mut Client) {
    client.send(play::serverbound::CLIENT_TICK_END, &[]);
    std::thread::sleep(super::game::TICK * 2);
}

/// Moves the player from `from` to `to` in steps short enough to be
/// accepted as walking, also when the server is a tick late and gets two at once.
fn walk_to(client: &mut Client, from: [f64; 3], to: [f64; 3]) {
    const STEP: f64 = 7.0;
    let distance = from
        .iter()
        .zip(to)
        .map(|(a, b)| (b - a) * (b - a))
        .sum::<f64>()
        .sqrt();
    let steps = (distance / STEP).ceil().max(1.0) as u32;
    for step in 1..=steps {
        let t = f64::from(step) / f64::from(steps);
        let mut body = Vec::new();
        for (a, b) in from.iter().zip(to) {
            body.extend((a + (b - a) * t).to_be_bytes());
        }
        body.push(1);
        client.send(play::serverbound::MOVE_PLAYER_POS, &body);
        end_tick(client);
    }
}

/// Reads the first Synchronize Player Position after joining.
fn spawn_position(client: &mut Client) -> [f64; 3] {
    // finish_login stops at the teleport; its body starts with the teleport
    // id VarInt (1) and then x, y, z as doubles.
    let teleport = client.last_teleport.clone().expect("teleport");
    let mut position = [0.0; 3];
    for (axis, value) in position.iter_mut().enumerate() {
        let start = 1 + axis * 8;
        *value = f64::from_be_bytes(teleport[start..start + 8].try_into().expect("double"));
    }
    position
}

#[test]
fn players_and_journaled_edits_survive_a_restart() {
    use crate::storage::journal::{BlockEdit, Edit, Journal};
    use crate::storage::world_files::WorldFiles;
    let dir = temp_dir();
    let world = dir.join("world");
    {
        let server = start_in(&dir, false, None);
        let mut client = Client::connect(server.address);
        client.handshake(intent::LOGIN);
        client.hello("Saver");
        client.finish_login();
        client.send(play::serverbound::ACCEPT_TELEPORTATION, &[1]);
        let spawn = spawn_position(&mut client);
        walk_to(&mut client, spawn, [10.5, 70.0, -8.5]);
        let mut moved = Vec::new();
        for value in [10.5f64, 70.0, -8.5] {
            moved.extend(value.to_be_bytes());
        }
        moved.extend(45.0f32.to_be_bytes());
        moved.extend(10.0f32.to_be_bytes());
        moved.push(1);
        client.send(play::serverbound::MOVE_PLAYER_POS_ROT, &moved);
        // Turning in place sends rotation only; it must still be saved.
        let mut turned = 135.0f32.to_be_bytes().to_vec();
        turned.extend(5.0f32.to_be_bytes());
        turned.push(1);
        client.send(play::serverbound::MOVE_PLAYER_ROT, &turned);
        // The reply to a command comes only after the game loop handled the
        // moves sent before it; hanging up earlier could lose them, because
        // closing with unread data resets the connection.
        run_command(&mut client, "version");
        while !next_message(&mut client).starts_with("RustMC") {}
        drop(client);
        wait_for_online(server.address, 0);
    }
    // Leave an edit in the journal, as a crash after a tick would.
    let edit = BlockEdit {
        x: 5,
        y: 100,
        z: 5,
        state: crate::server::world::flat::Block::Obsidian as u32,
    };
    {
        let (mut journal, _) =
            Journal::open(&WorldFiles::new(&world).journal_directory()).expect("journal");
        journal.append(&Edit::Block(edit)).expect("append");
        journal.sync().expect("sync");
    }
    {
        let server = start_in(&dir, false, None);
        let mut client = Client::connect(server.address);
        client.handshake(intent::LOGIN);
        client.hello("Saver");
        client.finish_login();
        assert_eq!(spawn_position(&mut client), [10.5, 70.0, -8.5]);
    }
    let files = WorldFiles::new(&world);
    let saved = files
        .load_player(&offline_uuid("Saver"), |_| None)
        .expect("load")
        .expect("saved");
    assert_eq!(
        (saved.yaw, saved.pitch),
        (135.0, 5.0),
        "rotation-only turn was saved"
    );
    let tables =
        crate::chunk_adapter::RegistryTables::from_provisioned(&registry_table()).expect("tables");
    let column = files
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved");
    assert_eq!(
        column.get(5, 100, 5),
        Some(edit.state),
        "the journaled edit was saved"
    );
    let (_, replay) = Journal::open(&files.journal_directory()).expect("journal");
    assert!(replay.is_empty(), "the journal was emptied after the save");
    drop(TempDir(dir));
}

/// Joins `name` and confirms the first teleport as the official client does:
/// with the position and rotation it ended up at after the id.
fn join_playing(address: SocketAddr, name: &str) -> Client {
    let mut client = Client::connect(address);
    client.handshake(intent::LOGIN);
    client.hello(name);
    client.finish_login();
    let mut confirmation = vec![1];
    for value in spawn_position(&mut client) {
        confirmation.extend(value.to_be_bytes());
    }
    confirmation.extend([0.0f32; 2].into_iter().flat_map(f32::to_be_bytes));
    client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirmation);
    client
}

/// Reads packets until one with `id` arrives, answering keep-alives and
/// chunk batches on the way. Bounded by time, not by count: keep-alives keep
/// the socket busy, so a missing packet would otherwise never time out.
fn receive_until(client: &mut Client, id: u32) -> Packet {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        let packet = client.receive();
        answer_like_a_client(client, &packet);
        if packet.id == id {
            return packet;
        }
    }
    panic!("packet {id} never arrived");
}

/// Collects packets for `duration`, answering as a real client does.
fn collect_for(client: &mut Client, duration: Duration) -> Vec<Packet> {
    collect_until(client, duration, |_| true)
}

/// Collects packets for `duration`, and then on until `complete`: a slow
/// machine answers late. Gives up after ten seconds more, so that the
/// assertions of the test say what is missing.
fn collect_until(
    client: &mut Client,
    duration: Duration,
    complete: impl Fn(&[Packet]) -> bool,
) -> Vec<Packet> {
    let mut out = Vec::new();
    let end = std::time::Instant::now() + duration.mul_f64(time_scale());
    let limit = end + Duration::from_secs(10);
    let _ = client
        .stream
        .set_read_timeout(Some(Duration::from_millis(30)));
    loop {
        let now = std::time::Instant::now();
        if now >= limit || (now >= end && complete(&out)) {
            break;
        }
        if let Some(packet) = client.try_recv() {
            answer_like_a_client(client, &packet);
            out.push(packet);
        }
    }
    let _ = client
        .stream
        .set_read_timeout(Some(Duration::from_secs(10)));
    out
}

/// Network ids of the entities of type `kind` that `packets` add.
fn added_entities(packets: &[Packet], kind: u32) -> Vec<i32> {
    packets
        .iter()
        .filter(|packet| packet.id == play::clientbound::ADD_ENTITY)
        .filter_map(|packet| {
            let (entity_id, read) = read_varint(&packet.body).ok()??;
            // The UUID comes before the type.
            let (entity_type, _) = read_varint(&packet.body[read + 16..]).ok()??;
            (entity_type == kind).then_some(entity_id as i32)
        })
        .collect()
}

/// Whether `packets` hold the entity data of `entity_id`.
fn has_entity_data(packets: &[Packet], entity_id: i32) -> bool {
    packets.iter().any(|packet| {
        packet.id == play::clientbound::SET_ENTITY_DATA
            && matches!(read_varint(&packet.body), Ok(Some((id, _))) if id as i32 == entity_id)
    })
}

/// Whether `packets` add at least `count` entities of type `kind` with their data.
fn has_described(packets: &[Packet], kind: u32, count: usize) -> bool {
    let described = added_entities(packets, kind)
        .into_iter()
        .filter(|&entity_id| has_entity_data(packets, entity_id));
    described.count() >= count
}

/// The position and state of a Block Update body.
fn block_update_of(packet: &Packet) -> ((i32, i32, i32), u32) {
    let packed = i64::from_be_bytes(packet.body[..8].try_into().expect("position"));
    let (state, _) = read_varint(&packet.body[8..]).unwrap().unwrap();
    (
        crate::discovery_java::actions::unpack_block_pos(packed),
        state,
    )
}

fn use_item_on(pos: (i32, i32, i32), face: u32, sequence: u32) -> Vec<u8> {
    let mut body = Vec::new();
    put_varint(0, &mut body); // main hand
    body.extend(crate::java_wire::pack_block_position(pos.0, pos.1, pos.2).to_be_bytes());
    put_varint(face, &mut body);
    for cursor in [0.5f32, 1.0, 0.5] {
        body.extend(cursor.to_be_bytes());
    }
    body.extend([0, 0]); // not inside a block, no world border hit
    put_varint(sequence, &mut body);
    body
}

#[test]
fn placed_and_broken_blocks_reach_other_players_and_survive_a_restart() {
    use crate::item::ItemStack;
    use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
    use crate::server::world::flat::Block;
    let dir = temp_dir();
    let top;
    {
        let server = start_in(&dir, false, None);
        let mut builder = join_playing(server.address, "Builder");
        let mut watcher = join_playing(server.address, "Watcher");
        receive_until(&mut builder, play::clientbound::CHUNK_BATCH_FINISHED);
        receive_until(&mut watcher, play::clientbound::CHUNK_BATCH_FINISHED);
        let surface = spawn_position(&mut builder)[1] as i32;
        let ids = ProtocolIds::from_json_str(std::path::Path::new("r.json"), REGISTRIES_REPORT)
            .expect("ids");
        let dynamic = DynamicRegistryIds::default();
        let mut slot = 36i16.to_be_bytes().to_vec(); // hotbar slot 0
        let stone = ItemStack::try_new("minecraft:stone", 64, 64).expect("stack");
        crate::protocol::slot::encode_slot(&Some(stone), &ids, &dynamic, &mut slot).expect("slot");
        builder.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &slot);
        // Place on top of the ground two columns away from spawn.
        top = crate::server::world::flat::SURFACE_Y;
        let ground = (2, top - 1, 0);
        builder.send(play::serverbound::USE_ITEM_ON, &use_item_on(ground, 1, 7));
        let ack = receive_until(&mut builder, play::clientbound::BLOCK_CHANGED_ACK);
        assert_eq!(read_varint(&ack.body).unwrap().unwrap().0, 7);
        let seen = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
        assert_eq!(block_update_of(&seen), ((2, top, 0), Block::Stone as u32));
        // Placing into a player's body is refused and corrected.
        builder.send(
            play::serverbound::USE_ITEM_ON,
            &use_item_on((0, surface - 1, 0), 1, 8),
        );
        let corrected = receive_until(&mut builder, play::clientbound::BLOCK_UPDATE);
        assert_eq!(
            block_update_of(&corrected),
            ((0, surface, 0), Block::Air as u32)
        );
        // Breaking in Creative is instant and reaches the watcher.
        let mut dig = Vec::new();
        put_varint(0, &mut dig); // started digging
        dig.extend(crate::java_wire::pack_block_position(2, top, 0).to_be_bytes());
        dig.push(1);
        put_varint(9, &mut dig);
        builder.send(play::serverbound::PLAYER_ACTION, &dig);
        let broken = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
        assert_eq!(block_update_of(&broken), ((2, top, 0), Block::Air as u32));
        // An empty off hand places nothing: the main hand's block is not used.
        let mut off_hand = use_item_on(ground, 1, 11);
        off_hand[0] = 1;
        builder.send(play::serverbound::USE_ITEM_ON, &off_hand);
        let refused = receive_until(&mut builder, play::clientbound::BLOCK_UPDATE);
        assert_eq!(
            block_update_of(&refused),
            ((2, top, 0), Block::Air as u32),
            "the actor's own break"
        );
        let refused = receive_until(&mut builder, play::clientbound::BLOCK_UPDATE);
        assert_eq!(block_update_of(&refused), ((2, top, 0), Block::Air as u32));
        // Cancelling a dig changes nothing and is still acknowledged.
        let mut cancel = Vec::new();
        put_varint(2, &mut cancel);
        cancel.extend(crate::java_wire::pack_block_position(2, top - 1, 0).to_be_bytes());
        cancel.push(1);
        put_varint(12, &mut cancel);
        builder.send(play::serverbound::PLAYER_ACTION, &cancel);
        let acknowledged = |client: &mut Client| {
            let ack = receive_until(client, play::clientbound::BLOCK_CHANGED_ACK);
            read_varint(&ack.body).unwrap().unwrap().0
        };
        assert_eq!(acknowledged(&mut builder), 12);
        // Place again so a block is left for the restart.
        builder.send(play::serverbound::USE_ITEM_ON, &use_item_on(ground, 1, 10));
        let placed = receive_until(&mut watcher, play::clientbound::BLOCK_UPDATE);
        assert_eq!(block_update_of(&placed).1, Block::Stone as u32);
    }
    let tables =
        crate::chunk_adapter::RegistryTables::from_provisioned(&registry_table()).expect("tables");
    let column = crate::storage::world_files::WorldFiles::new(&dir.join("world"))
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved");
    assert_eq!(column.get(2, top, 0), Some(Block::Stone as u32));
    drop(TempDir(dir));
}

#[test]
fn two_players_see_each_other_join_move_and_leave() {
    let server = start(false, None);
    let mut builder = join_playing(server.address, "Builder");
    receive_until(&mut builder, play::clientbound::CHUNK_BATCH_FINISHED);
    let mut watcher = join_playing(server.address, "Watcher");
    // The joining player's tab list lists both players.
    let info = receive_until(&mut watcher, play::clientbound::PLAYER_INFO_UPDATE);
    let listed = crate::protocol::player_info::PlayerInfoUpdatePacket::decode_payload(&info.body)
        .expect("player info");
    let mut names: Vec<_> = listed.entries.iter().map(|e| e.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["Builder", "Watcher"]);
    // The earlier player learns about the new one, first in the chat.
    let said = receive_until(&mut builder, play::clientbound::SYSTEM_CHAT);
    assert!(says_that_player(&said, "joined", "Watcher"));
    let joined = receive_until(&mut builder, play::clientbound::PLAYER_INFO_UPDATE);
    let joined = crate::protocol::player_info::PlayerInfoUpdatePacket::decode_payload(&joined.body)
        .expect("player info");
    assert_eq!(joined.entries.len(), 1);
    assert_eq!(joined.entries[0].name, "Watcher");
    // Each sees the other's entity once it has the chunk they stand in.
    let spawned = receive_until(&mut watcher, play::clientbound::ADD_ENTITY);
    let (builder_entity, n) = read_varint(&spawned.body).unwrap().unwrap();
    assert_eq!(spawned.body[n..n + 16], offline_uuid("Builder"));
    receive_until(&mut builder, play::clientbound::ADD_ENTITY);
    // Movement reaches the watcher.
    let builder_spawn = spawn_position(&mut builder);
    let mut moved = Vec::new();
    for value in [3.5f64, builder_spawn[1], 4.5] {
        moved.extend(value.to_be_bytes());
    }
    moved.push(1);
    builder.send(play::serverbound::MOVE_PLAYER_POS, &moved);
    let sync = receive_until(&mut watcher, play::clientbound::ENTITY_POSITION_SYNC);
    let (entity, n) = read_varint(&sync.body).unwrap().unwrap();
    assert_eq!(entity, builder_entity);
    let (path, m) = read_varint(&sync.body[n..]).unwrap().unwrap();
    assert_eq!(path, 0, "linear path");
    let at = n + m;
    let x = f64::from_be_bytes(sync.body[at..at + 8].try_into().expect("x"));
    assert_eq!(x, 3.5);
    // Leaving is said, and removes the entity and the tab-list entry.
    drop(builder);
    let said = receive_until(&mut watcher, play::clientbound::SYSTEM_CHAT);
    assert!(says_that_player(&said, "left", "Builder"));
    let gone = receive_until(&mut watcher, play::clientbound::PLAYER_INFO_REMOVE);
    assert_eq!(gone.body[1..17], offline_uuid("Builder"));
    let removed = receive_until(&mut watcher, play::clientbound::REMOVE_ENTITIES);
    assert_eq!(read_varint(&removed.body).unwrap().unwrap().0, 1);
    assert_eq!(
        read_varint(&removed.body[1..]).unwrap().unwrap().0,
        builder_entity
    );
}

#[test]
fn a_move_of_more_than_ten_blocks_is_undone() {
    let server = start(false, None);
    let mut client = join_playing(server.address, "Jumper");
    let spawn = spawn_position(&mut client);
    let mut far = Vec::new();
    for value in [spawn[0] + 50.0, spawn[1], spawn[2]] {
        far.extend(value.to_be_bytes());
    }
    far.push(1);
    client.send(play::serverbound::MOVE_PLAYER_POS, &far);
    let back = receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let (teleport, n) = read_varint(&back.body).unwrap().unwrap();
    assert_eq!(teleport, 2, "a new teleport id");
    let x = f64::from_be_bytes(back.body[n..n + 8].try_into().expect("x"));
    assert_eq!(x, spawn[0], "back to the last accepted position");
}

#[test]
fn a_client_that_moves_twice_in_one_tick_is_disconnected() {
    let server = start(false, None);
    let mut client = join_playing(server.address, "Twice");
    let [x, y, z] = spawn_position(&mut client);
    let mut body = Vec::new();
    for value in [x, y + 0.1, z] {
        body.extend(value.to_be_bytes());
    }
    body.push(0);
    client.send(play::serverbound::MOVE_PLAYER_POS, &body);
    client.send(play::serverbound::MOVE_PLAYER_POS, &body);
    receive_until(&mut client, play::clientbound::DISCONNECT);
}

#[test]
fn a_survival_player_cannot_stay_in_the_air_nor_pass_the_floor() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("ops.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Hover","level":4,"bypassesPlayerLimit":false}}]"#,
            crate::net::identity::uuid_text(&offline_uuid("Hover"))
        ),
    )
    .expect("ops");
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Hover");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    run_command(&mut client, "gamemode survival");
    receive_until(&mut client, play::clientbound::GAME_EVENT);
    let x = spawn_position(&mut client)[0];
    let top = f64::from(crate::server::world::flat::SURFACE_Y);
    move_to(&mut client, [x, top, 0.5], true);
    move_to(&mut client, [x, top - 1.0, 0.5], true);
    let back = receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let (teleport, n) = read_varint(&back.body).unwrap().unwrap();
    let y = f64::from_be_bytes(back.body[n + 8..n + 16].try_into().expect("y"));
    assert_eq!(y, top, "back on the floor");
    let mut accept = Vec::new();
    put_varint(teleport, &mut accept);
    client.send(play::serverbound::ACCEPT_TELEPORTATION, &accept);

    let began = std::time::Instant::now();
    move_to(&mut client, [x, top + 4.0, 0.5], false);
    let bye = receive_until(&mut client, play::clientbound::DISCONNECT);
    assert!(
        began.elapsed() >= Duration::from_secs(3),
        "a jump is allowed"
    );
    assert!(String::from_utf8_lossy(&bye.body).contains("multiplayer.disconnect.flying"));
}

/// Sends a Chat Command (the command text without its slash).
fn run_command(client: &mut Client, command: &str) {
    let mut body = Vec::new();
    crate::java_wire::put_string(command, &mut body);
    client.send(play::serverbound::CHAT_COMMAND, &body);
}

/// Whether a System Chat Message says that `event` (`joined` or `left`)
/// happened to the player `name`.
fn says_that_player(packet: &Packet, event: &str, name: &str) -> bool {
    let text = String::from_utf8_lossy(&packet.body);
    packet.id == play::clientbound::SYSTEM_CHAT
        && text.contains(&format!("multiplayer.player.{event}"))
        && text.contains(name)
}

/// The text of the next System Chat Message that is not about somebody coming
/// or going.
fn next_message(client: &mut Client) -> String {
    let packet = loop {
        let packet = receive_until(client, play::clientbound::SYSTEM_CHAT);
        if !says_that_player(&packet, "", "") {
            break packet;
        }
    };
    crate::protocol::chat::SystemChatMessagePacket::decode_payload(&packet.body)
        .expect("system chat")
        .content
        .to_plain_text()
}

/// Waits for a System Chat Message with exactly `text`, skipping others
/// (broadcasts the client also receives).
fn expect_message(client: &mut Client, text: &str) {
    for _ in 0..16 {
        if next_message(client) == text {
            return;
        }
    }
    panic!("message {text:?} never arrived");
}

#[test]
fn operators_run_commands_others_are_refused_and_chat_reaches_everyone() {
    let dir = temp_dir();
    let admin = offline_uuid("Admin");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("ops.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Admin","level":4,"bypassesPlayerLimit":false}}]"#,
            crate::net::identity::uuid_text(&admin)
        ),
    )
    .expect("ops");
    let mut server = start_in(&dir, false, None);
    let mut op = join_playing(server.address, "Admin");
    receive_until(&mut op, play::clientbound::CHUNK_BATCH_FINISHED);
    let mut guest = join_playing(server.address, "Guest");
    receive_until(&mut guest, play::clientbound::CHUNK_BATCH_FINISHED);

    run_command(&mut op, "give @s stone 70");
    let slot = receive_until(&mut op, play::clientbound::CONTAINER_SET_SLOT);
    assert_eq!(slot.body[0], 0, "player window");
    assert_eq!(next_message(&mut op), "Gave 70 [minecraft:stone] to Admin");

    run_command(&mut op, "time set noon");
    receive_until(&mut guest, play::clientbound::SET_TIME);
    assert_eq!(next_message(&mut op), "Set the time to 6000");

    run_command(&mut guest, "stop");
    assert_eq!(
        next_message(&mut guest),
        "You do not have permission to use /stop"
    );
    // No way of writing it gets around the permission.
    for hidden in [" stop", "/stop", " /stop", "//stop", "/ stop", "/ /stop"] {
        run_command(&mut guest, hidden);
        let reply = next_message(&mut guest);
        assert!(
            reply.starts_with("You do not have permission") || reply.starts_with("Unknown command"),
            "{hidden:?}: {reply}"
        );
    }
    run_command(&mut guest, "list");
    assert_eq!(
        next_message(&mut guest),
        "There are 2 of a max of 2 players online: Admin, Guest"
    );

    let mut chat = Vec::new();
    crate::java_wire::put_string("hello there", &mut chat);
    chat.extend(0i64.to_be_bytes()); // timestamp
    chat.extend(0i64.to_be_bytes()); // salt
    chat.push(0); // no signature
    put_varint(0, &mut chat); // message count
    chat.extend([0, 0, 0]); // acknowledged
    chat.push(0); // checksum
    // Each player's messages are counted from 0, and the sender gets them too.
    for index in 0..2 {
        op.send(play::serverbound::CHAT, &chat);
        for client in [&mut op, &mut guest] {
            let heard = receive_until(client, play::clientbound::PLAYER_CHAT).body;
            assert_eq!(heard[0], index);
            assert_eq!(heard[1..17], admin);
            // Its place among signed messages, no signature, and the text.
            assert_eq!(heard[17..19], [0, 0]);
            assert_eq!(
                read_string(&heard[19..], 256).expect("text").0,
                "hello there"
            );
        }
    }

    // Who wants to see only commands gets no chat, and who has it off cannot
    // chat either.
    let chat_setting = |mode| {
        let mut body = Vec::new();
        crate::java_wire::put_string("en_us", &mut body);
        body.extend([8, mode, 1, 0x7f, 1, 0, 1, 0]);
        body
    };
    guest.send(play::serverbound::CLIENT_INFORMATION, &chat_setting(1));
    guest.send(play::serverbound::CHAT, &chat);
    receive_until(&mut op, play::clientbound::PLAYER_CHAT);
    run_command(&mut guest, "list");
    let mut before = Vec::new();
    while before.last() != Some(&play::clientbound::SYSTEM_CHAT) {
        let packet = guest.receive();
        answer_like_a_client(&mut guest, &packet);
        before.push(packet.id);
    }
    assert!(!before.contains(&play::clientbound::PLAYER_CHAT));
    guest.send(play::serverbound::CLIENT_INFORMATION, &chat_setting(2));
    guest.send(play::serverbound::CHAT, &chat);
    let refused = receive_until(&mut guest, play::clientbound::SYSTEM_CHAT).body;
    assert!(
        refused
            .windows(21)
            .any(|part| part == b"chat.disabled.options")
    );
    guest.send(play::serverbound::CLIENT_INFORMATION, &chat_setting(0));

    // Teleporting to a player takes their rotation as well.
    let mut turned = 135.0f32.to_be_bytes().to_vec();
    turned.extend(5.0f32.to_be_bytes());
    turned.push(1);
    guest.send(play::serverbound::MOVE_PLAYER_ROT, &turned);
    run_command(&mut guest, "list");
    expect_message(
        &mut guest,
        "There are 2 of a max of 2 players online: Admin, Guest",
    );
    run_command(&mut op, "tp Guest");
    let teleport = receive_until(&mut op, play::clientbound::PLAYER_POSITION);
    let (_, n) = read_varint(&teleport.body).unwrap().unwrap();
    // The position and the velocity come first, three doubles each.
    let rotation = &teleport.body[n + 48..n + 56];
    assert_eq!(rotation[..4], 135.0f32.to_be_bytes());
    assert_eq!(rotation[4..], 5.0f32.to_be_bytes());

    run_command(&mut op, "say building now");
    let said = receive_until(&mut guest, play::clientbound::DISGUISED_CHAT).body;
    let (text, rest) = ChatComponent::read_network_nbt(&said).expect("text");
    assert_eq!(text.to_plain_text(), "building now");
    assert_eq!(rest[0], 2, "the second chat type of the manifest");

    run_command(&mut op, "kick Guest");
    receive_until(&mut guest, play::clientbound::DISCONNECT);
    expect_message(&mut op, "Kicked Guest: Kicked by an operator");

    run_command(&mut op, "stop");
    let thread = server.thread.take().expect("thread");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !thread.is_finished() {
        assert!(
            std::time::Instant::now() < deadline,
            "/stop stopped the server"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(thread.join().expect("join").is_ok());
}

#[test]
fn too_much_chat_or_too_many_commands_disconnect_a_player() {
    // With a limit of one second the first message is already too much.
    let server = start_in_with(&temp_dir(), false, None, |config| {
        config.chat_spam_threshold_seconds = 1;
        config.command_spam_threshold_seconds = 1;
    });
    let mut chat = Vec::new();
    crate::java_wire::put_string("x", &mut chat);
    chat.extend_from_slice(&[0; 22]);
    let mut command = Vec::new();
    crate::java_wire::put_string("list", &mut command);
    for (name, packet, body, answer) in [
        (
            "Chatter",
            play::serverbound::CHAT,
            chat,
            play::clientbound::PLAYER_CHAT,
        ),
        (
            "Commander",
            play::serverbound::CHAT_COMMAND,
            command,
            play::clientbound::SYSTEM_CHAT,
        ),
    ] {
        let mut player = join_playing(server.address, name);
        receive_until(&mut player, play::clientbound::CHUNK_BATCH_FINISHED);
        player.send(packet, &body);
        receive_until(&mut player, answer);
        let reason = receive_until(&mut player, play::clientbound::DISCONNECT).body;
        assert!(
            reason.windows(15).any(|part| part == b"disconnect.spam"),
            "{name}"
        );
    }
}

#[test]
fn names_that_differ_only_in_case_need_the_exact_spelling() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Alex"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Alex","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");
    let server = start_in(&dir, false, None);
    let mut upper = join_playing(server.address, "Alex");
    receive_until(&mut upper, play::clientbound::CHUNK_BATCH_FINISHED);
    run_command(&mut upper, "gamemode creative ALEX");
    expect_message(&mut upper, "Set game mode to Creative Mode for Alex");
    let _lower = join_playing(server.address, "alex");
    wait_for_online(server.address, 2);
    run_command(&mut upper, "gamemode creative ALEX");
    expect_message(
        &mut upper,
        "Several players are called ALEX; use the exact spelling",
    );
    run_command(&mut upper, "gamemode creative alex");
    expect_message(&mut upper, "Set game mode to Creative Mode for alex");
}

#[test]
fn a_new_world_records_its_seed_before_anyone_joins() {
    let dir = temp_dir();
    let server = start_in(&dir, false, None);
    // Written with the spawn, once the server has found one; players are only
    // let in after that.
    let files = crate::storage::world_files::WorldFiles::new(&dir.join("world"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let level = loop {
        if let Some(level) = files.load_level().expect("load") {
            break level;
        }
        assert!(std::time::Instant::now() < deadline, "level never saved");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(level.seed, 0);
    drop(server);
}

#[test]
fn blocks_mined_in_survival_drop_items_that_players_pick_up() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("ops.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Miner","level":4,"bypassesPlayerLimit":false}}]"#,
            crate::net::identity::uuid_text(&offline_uuid("Miner"))
        ),
    )
    .expect("ops");
    let server = start_in(&dir, false, None);
    let mut miner = join_playing(server.address, "Miner");
    receive_until(&mut miner, play::clientbound::CHUNK_BATCH_FINISHED);
    run_command(&mut miner, "gamemode survival");
    receive_until(&mut miner, play::clientbound::GAME_EVENT);
    // Stand beside the ground block two columns from spawn and mine it.
    let top = crate::server::world::flat::SURFACE_Y;
    move_to(&mut miner, [2.5, f64::from(top), 1.5], true);
    let mut start = Vec::new();
    put_varint(0, &mut start); // started digging
    start.extend(crate::java_wire::pack_block_position(2, top - 1, 0).to_be_bytes());
    start.push(1);
    put_varint(2, &mut start);
    miner.send(play::serverbound::PLAYER_ACTION, &start);
    let _ = receive_until(&mut miner, play::clientbound::BLOCK_CHANGED_ACK);
    // Grass block (hardness 0.6) takes 18 ticks by hand; wait 15 ticks (>= 0.7 threshold).
    std::thread::sleep(Duration::from_millis(800).mul_f64(time_scale()));
    let mut dig = Vec::new();
    put_varint(3, &mut dig); // finished digging
    dig.extend(crate::java_wire::pack_block_position(2, top - 1, 0).to_be_bytes());
    dig.push(1);
    put_varint(3, &mut dig);
    miner.send(play::serverbound::PLAYER_ACTION, &dig);
    let spawned = receive_until(&mut miner, play::clientbound::ADD_ENTITY);
    let (entity, n) = read_varint(&spawned.body).unwrap().unwrap();
    let (entity_type, _) = read_varint(&spawned.body[n + 16..]).unwrap().unwrap();
    assert_eq!(entity_type, 72, "an item entity");
    // Into the hole, where the item lies.
    move_to(&mut miner, [2.5, f64::from(top) - 1.0, 0.5], true);
    let metadata = receive_until(&mut miner, play::clientbound::SET_ENTITY_DATA);
    assert_eq!(read_varint(&metadata.body).unwrap().unwrap().0, entity);
    // The inventory update comes first, then the pickup animation.
    let slot = receive_until(&mut miner, play::clientbound::CONTAINER_SET_SLOT);
    assert_eq!(slot.body[0], 0, "into the player inventory");
    let taken = receive_until(&mut miner, play::clientbound::TAKE_ITEM_ENTITY);
    let (collected, _) = read_varint(&taken.body).unwrap().unwrap();
    assert_eq!(collected, entity, "the miner picked it up");
    let removed = receive_until(&mut miner, play::clientbound::REMOVE_ENTITIES);
    assert_eq!(read_varint(&removed.body[1..]).unwrap().unwrap().0, entity);
}

/// Sends a position with an on-ground flag.
fn move_to(client: &mut Client, [x, y, z]: [f64; 3], on_ground: bool) {
    let mut body = Vec::new();
    for value in [x, y, z] {
        body.extend(value.to_be_bytes());
    }
    body.push(u8::from(on_ground));
    client.send(play::serverbound::MOVE_PLAYER_POS, &body);
    end_tick(client);
}

/// Moves up or down through the air, 4 blocks at a time: as fast as a player
/// ever falls. If the server is late and gets five of them in one tick, that is
/// still not too far.
fn glide(client: &mut Client, from: [f64; 3], to: [f64; 3]) {
    const STEP: f64 = 4.0;
    let steps = ((to[1] - from[1]).abs() / STEP).ceil() as u32;
    for step in 1..=steps {
        let height = from[1] + (to[1] - from[1]) * f64::from(step) / f64::from(steps);
        move_to(client, [to[0], height, to[2]], false);
    }
}

#[test]
fn a_long_fall_kills_and_the_player_respawns_with_full_health() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("ops.json"),
        format!(
            r#"[{{"uuid":"{}","name":"Faller","level":4,"bypassesPlayerLimit":false}}]"#,
            crate::net::identity::uuid_text(&offline_uuid("Faller"))
        ),
    )
    .expect("ops");
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Faller");
    let spawn = spawn_position(&mut client);
    let health = receive_until(&mut client, play::clientbound::SET_HEALTH);
    assert_eq!(health.body[..4], 20f32.to_be_bytes(), "full health on join");
    run_command(&mut client, "gamemode survival");
    receive_until(&mut client, play::clientbound::GAME_EVENT);
    run_command(&mut client, "give @s stone 1");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
    // Skin layers 0x35, the left arm, and the sneaking key held.
    let mut settings = Vec::new();
    put_string("en_us", &mut settings);
    settings.extend_from_slice(&[8, 0, 1, 0x35, 0, 0, 1, 0]);
    client.send(play::serverbound::CLIENT_INFORMATION, &settings);
    client.send(play::serverbound::PLAYER_INPUT, &[0x20]);
    let top = [spawn[0], spawn[1] + 28.0, spawn[2]];
    glide(&mut client, spawn, top);
    glide(&mut client, top, spawn);
    // The landing itself comes without a position.
    client.send(play::serverbound::MOVE_PLAYER_STATUS_ONLY, &[1]);
    let kill = receive_until(&mut client, play::clientbound::PLAYER_COMBAT_KILL);
    assert!(!kill.body.is_empty(), "the respawn screen");
    assert_eq!(next_message(&mut client), "Faller fell from a high place");
    let mut respawn = Vec::new();
    put_varint(0, &mut respawn); // perform respawn
    // Long enough for the dropped stone to become collectable.
    thread::sleep(Duration::from_secs(1));
    client.send(play::serverbound::CLIENT_COMMAND, &respawn);
    loop {
        let packet = client.receive();
        assert_ne!(
            packet.id,
            play::clientbound::TAKE_ITEM_ENTITY,
            "the dead do not pick up what they dropped"
        );
        if packet.id == play::clientbound::RESPAWN {
            break;
        }
    }
    let health = receive_until(&mut client, play::clientbound::SET_HEALTH);
    assert_eq!(
        health.body[..4],
        20f32.to_be_bytes(),
        "full health after respawn"
    );
    let wait = receive_until(&mut client, play::clientbound::GAME_EVENT);
    assert_eq!(
        wait.body[0],
        crate::server::join::GAME_EVENT_START_WAITING_FOR_CHUNKS,
        "the client may leave its loading screen"
    );
    let position = receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let (_, n) = read_varint(&position.body).unwrap().unwrap();
    let y = f64::from_be_bytes(position.body[n + 8..n + 16].try_into().expect("y"));
    assert_eq!(y, spawn[1], "back at the world spawn");
    // The client starts with a new player, so it gets its own entity data
    // whole: health, arm and skin layers, and no sneaking (docs/PROVENANCE.md).
    let own = receive_until(&mut client, play::clientbound::SET_ENTITY_DATA);
    assert_eq!(
        own.body[1..],
        [
            0x09, 0x03, 0x41, 0xa0, 0x00, 0x00, 0x0f, 0x2a, 0x00, 0x10, 0x00, 0x35, 0xff
        ]
    );
}
