//! End-to-end tests of switchable blocks (doors, trapdoors, fence gates,
//! levers and buttons) over real loopback connections with two players.

use super::*;
use crate::discovery_java::actions::{UseItemOn, encode_use_item_on};
use crate::java_wire::unpack_block_position;
use crate::storage::journal::{BlockEdit, Journal};

/// How long to wait for what a click causes, and for a button to release;
/// generous, because the tests share a busy machine.
const REACTION_MS: u64 = 300;
/// Longest wait for something that comes later, such as a button release.
const WAIT_LIMIT: Duration = Duration::from_secs(10);

fn switch_registry_table() -> (String, std::collections::HashMap<String, u32>) {
    use crate::world::{Biome, Block};
    let mut states = serde_json::Map::new();
    let mut ids = std::collections::HashMap::new();
    let mut next_id: u32 = 0;
    for b in Block::ALL {
        let id = b as u32;
        states.insert(b.state_name().to_owned(), serde_json::json!(id));
        ids.insert(b.state_name().to_owned(), id);
        next_id = next_id.max(id + 1);
    }
    let extra = [
        "minecraft:oak_door[facing=north,half=lower,hinge=left,open=false,powered=false]",
        "minecraft:oak_door[facing=north,half=lower,hinge=left,open=true,powered=false]",
        "minecraft:oak_door[facing=north,half=upper,hinge=left,open=false,powered=false]",
        "minecraft:oak_door[facing=north,half=upper,hinge=left,open=true,powered=false]",
        "minecraft:iron_door[facing=north,half=lower,hinge=left,open=false,powered=false]",
        "minecraft:iron_door[facing=north,half=upper,hinge=left,open=false,powered=false]",
        "minecraft:oak_fence_gate[facing=north,in_wall=false,open=false,powered=false]",
        "minecraft:oak_fence_gate[facing=south,in_wall=false,open=true,powered=false]",
        "minecraft:oak_fence_gate[facing=south,in_wall=false,open=false,powered=false]",
        "minecraft:lever[face=floor,facing=north,powered=false]",
        "minecraft:lever[face=floor,facing=north,powered=true]",
        "minecraft:stone_button[face=floor,facing=north,powered=false]",
        "minecraft:stone_button[face=floor,facing=north,powered=true]",
    ];
    for name in extra {
        states.insert(name.to_owned(), serde_json::json!(next_id));
        ids.insert(name.to_owned(), next_id);
        next_id += 1;
    }
    let biomes: serde_json::Map<String, serde_json::Value> = Biome::ALL
        .iter()
        .enumerate()
        .map(|(id, b)| (b.identifier().to_owned(), serde_json::json!(id)))
        .collect();
    let json = serde_json::json!({
        "version": crate::chunk_adapter::SUPPORTED_VERSION,
        "protocol": crate::chunk_adapter::SUPPORTED_PROTOCOL,
        "block_state_count": next_id,
        "block_states": states,
        "biome_count": biomes.len(),
        "biomes": biomes,
    })
    .to_string();
    (json, ids)
}

const SWITCH_REGISTRIES: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:stone": { "protocol_id": 1 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } },
    "minecraft:sound_event": { "entries": {
        "minecraft:block.wooden_door.open": { "protocol_id": 1850 },
        "minecraft:block.wooden_door.close": { "protocol_id": 1849 },
        "minecraft:block.fence_gate.open": { "protocol_id": 629 },
        "minecraft:block.fence_gate.close": { "protocol_id": 628 },
        "minecraft:block.lever.click": { "protocol_id": 939 },
        "minecraft:block.stone_button.click_on": { "protocol_id": 1602 },
        "minecraft:block.stone_button.click_off": { "protocol_id": 1601 }
    } }
}"#;

fn start_switch_server(
    dir: &std::path::Path,
    edits: &[(i32, i32, i32, u32)],
) -> (TestServer, std::collections::HashMap<String, u32>) {
    let (table_json, ids) = switch_registry_table();
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, table_json).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, SWITCH_REGISTRIES).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    std::fs::write(
        items.join("stone.json"),
        r#"{"components":{"minecraft:max_stack_size":64}}"#,
    )
    .expect("item");
    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).expect("world dir");
    {
        let (mut journal, _) =
            Journal::open(&crate::storage::world_files::WorldFiles::new(&world_dir).journal_path())
                .expect("journal");
        for &(x, y, z, state) in edits {
            journal
                .append(BlockEdit { x, y, z, state })
                .expect("append edit");
        }
        journal.sync().expect("sync journal");
    }
    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.world_dir = world_dir;
    config.game_mode = crate::server::join::GameMode::Creative;
    config.generation_workers = 2;
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 2;
    config.motd = "switch-test".to_owned();
    let shutdown = Arc::new(AtomicBool::new(false));
    let (bound_tx, bound_rx) = mpsc::channel();
    let thread = {
        let shutdown = Arc::clone(&shutdown);
        thread::spawn(move || {
            run(config, shutdown, None, move |address| {
                let _ = bound_tx.send(address);
            })
        })
    };
    let address = bound_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("server bound");
    (
        TestServer {
            address,
            shutdown,
            thread: Some(thread),
            dir: None,
        },
        ids,
    )
}

fn decode_block_update(body: &[u8]) -> ((i32, i32, i32), u32) {
    let packed = i64::from_be_bytes(body[..8].try_into().expect("pos"));
    let (state, _) = read_varint(&body[8..]).expect("varint").expect("state");
    (unpack_block_position(packed), state)
}

fn decode_sound_id_and_pitch(body: &[u8]) -> (u32, f32) {
    let (holder, n1) = read_varint(body).expect("holder").expect("holder");
    let (_, n2) = read_varint(&body[n1..]).expect("source").expect("source");
    let offset = n1 + n2 + 12 + 4;
    let pitch = f32::from_be_bytes(body[offset..offset + 4].try_into().expect("pitch"));
    (holder - 1, pitch)
}

fn use_block(client: &mut Client, pos: (i32, i32, i32), face: u32, sequence: u32) {
    let body = encode_use_item_on(&UseItemOn {
        hand: 0,
        pos,
        face,
        cursor_x: 0.5,
        cursor_y: 0.5,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence,
    });
    client.send(play::serverbound::USE_ITEM_ON, &body);
}

fn collect_for(client: &mut Client, duration: Duration) -> Vec<Packet> {
    let mut out = Vec::new();
    let deadline = std::time::Instant::now() + duration;
    let _ = client
        .stream
        .set_read_timeout(Some(Duration::from_millis(40)));
    while std::time::Instant::now() < deadline {
        match client.try_recv() {
            Some(packet) => {
                // As a real client does; without it the server drops this one.
                // As a real client does: keep-alives, and chunk batch
                // acknowledgements, without which a chunk the server never
                // sent gets no block updates (issue #210).
                answer_like_a_client(client, &packet);
                out.push(packet);
            }
            None => continue,
        }
    }
    let _ = client
        .stream
        .set_read_timeout(Some(Duration::from_secs(10)));
    out
}

impl Client {
    pub(super) fn try_recv(&mut self) -> Option<Packet> {
        let mut buf = [0u8; 4096];
        loop {
            if let Ok(Some(packet)) = self.decoder.next_packet() {
                return Some(packet);
            }
            match self.stream.read(&mut buf) {
                Ok(0) => return None,
                Ok(n) => self.decoder.push(&buf[..n]).expect("push"),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return None;
                }
                Err(_) => return None,
            }
        }
    }
}

#[test]
fn doors_gates_levers_buttons_and_sneak_match_official_packets() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let (_, ids) = switch_registry_table();
    let base_y = crate::server::world::terrain::surface_y(crate::world::Generator::new(0), 0, 0);
    let door_pos = (0, base_y, 2);
    let door_top = (0, base_y + 1, 2);
    let iron_pos = (1, base_y, 2);
    let gate_pos = (2, base_y, 2);
    let lever_pos = (-1, base_y, 2);
    let button_pos = (-2, base_y, 2);

    let edits = [
        (0, base_y, 1, ids["minecraft:air"]),
        (1, base_y, 1, ids["minecraft:air"]),
        (
            door_pos.0,
            door_pos.1,
            door_pos.2,
            ids["minecraft:oak_door[facing=north,half=lower,hinge=left,open=false,powered=false]"],
        ),
        (
            door_top.0,
            door_top.1,
            door_top.2,
            ids["minecraft:oak_door[facing=north,half=upper,hinge=left,open=false,powered=false]"],
        ),
        (
            iron_pos.0,
            iron_pos.1,
            iron_pos.2,
            ids["minecraft:iron_door[facing=north,half=lower,hinge=left,open=false,powered=false]"],
        ),
        (
            gate_pos.0,
            gate_pos.1,
            gate_pos.2,
            ids["minecraft:oak_fence_gate[facing=north,in_wall=false,open=false,powered=false]"],
        ),
        (
            lever_pos.0,
            lever_pos.1,
            lever_pos.2,
            ids["minecraft:lever[face=floor,facing=north,powered=false]"],
        ),
        (
            button_pos.0,
            button_pos.1,
            button_pos.2,
            ids["minecraft:stone_button[face=floor,facing=north,powered=false]"],
        ),
    ];

    let (server, ids) = start_switch_server(&dir, &edits);
    let mut actor = join_playing(server.address, "Actor");
    receive_until(&mut actor, play::clientbound::CHUNK_BATCH_FINISHED);
    let mut obs = join_playing(server.address, "Observer");
    receive_until(&mut obs, play::clientbound::CHUNK_BATCH_FINISHED);

    // Put stone in Actor's hotbar slot 0 (window slot 36).
    let mut slot_body = 36i16.to_be_bytes().to_vec();
    put_varint(64, &mut slot_body);
    put_varint(1, &mut slot_body); // minecraft:stone
    slot_body.extend([0, 0]);
    actor.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &slot_body);

    // Drain initial packets.
    let _ = collect_for(&mut actor, Duration::from_millis(120));
    let _ = collect_for(&mut obs, Duration::from_millis(120));

    // 1. Clicking oak door while holding stone toggles both halves, does not
    // place stone, and plays sound to Observer only (not Actor).
    use_block(&mut actor, door_pos, 2, 1);
    let a_pkts = collect_for(&mut actor, Duration::from_millis(REACTION_MS));
    let o_pkts = collect_for(&mut obs, Duration::from_millis(REACTION_MS));
    let o_updates: Vec<_> = o_pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(o_updates.contains(&(
        door_pos,
        ids["minecraft:oak_door[facing=north,half=lower,hinge=left,open=true,powered=false]"]
    )));
    assert!(o_updates.contains(&(
        door_top,
        ids["minecraft:oak_door[facing=north,half=upper,hinge=left,open=true,powered=false]"]
    )));
    assert!(
        !o_updates.iter().any(|(pos, _)| *pos == (0, base_y, 1)),
        "held stone must not be placed when opening a door"
    );
    assert!(
        !a_pkts.iter().any(|p| p.id == play::clientbound::SOUND),
        "door sound is left to the clicking client"
    );
    let o_sounds: Vec<_> = o_pkts
        .iter()
        .filter(|p| p.id == play::clientbound::SOUND)
        .map(|p| decode_sound_id_and_pitch(&p.body).0)
        .collect();
    assert_eq!(o_sounds, vec![1850]);

    // 2. Sneaking while holding stone bypasses the door and places stone.
    actor.send(play::serverbound::PLAYER_INPUT, &[0x20]);
    use_block(&mut actor, door_pos, 2, 2);
    let o_pkts = collect_for(&mut obs, Duration::from_millis(REACTION_MS));
    let o_updates: Vec<_> = o_pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(o_updates.contains(&((0, base_y, 1), ids["minecraft:stone"])));
    actor.send(play::serverbound::PLAYER_INPUT, &[0x00]);
    let _ = collect_for(&mut actor, Duration::from_millis(80));

    // 3. Iron door does not open; holding stone places stone next to it.
    use_block(&mut actor, iron_pos, 2, 3);
    let o_pkts = collect_for(&mut obs, Duration::from_millis(REACTION_MS));
    let o_updates: Vec<_> = o_pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(o_updates.contains(&((1, base_y, 1), ids["minecraft:stone"])));
    assert!(!o_pkts.iter().any(|p| p.id == play::clientbound::SOUND));

    // 4. Fence gate opens away from Actor (default yaw 0 = South -> flips north to south).
    use_block(&mut actor, gate_pos, 2, 4);
    let o_pkts = collect_for(&mut obs, Duration::from_millis(REACTION_MS));
    let o_updates: Vec<_> = o_pkts
        .iter()
        .filter(|p| p.id == play::clientbound::BLOCK_UPDATE)
        .map(|p| decode_block_update(&p.body))
        .collect();
    assert!(o_updates.contains(&(
        gate_pos,
        ids["minecraft:oak_fence_gate[facing=south,in_wall=false,open=true,powered=false]"]
    )));

    // 5. Lever toggles on (pitch 0.6) and sends sound to BOTH Actor and Observer.
    let _ = collect_for(&mut actor, Duration::from_millis(60));
    use_block(&mut actor, lever_pos, 1, 5);
    let a_pkts = collect_for(&mut actor, Duration::from_millis(REACTION_MS));
    let o_pkts = collect_for(&mut obs, Duration::from_millis(REACTION_MS));
    let a_lever: Vec<_> = a_pkts
        .iter()
        .filter(|p| p.id == play::clientbound::SOUND)
        .map(|p| decode_sound_id_and_pitch(&p.body))
        .collect();
    let o_lever: Vec<_> = o_pkts
        .iter()
        .filter(|p| p.id == play::clientbound::SOUND)
        .map(|p| decode_sound_id_and_pitch(&p.body))
        .collect();
    assert_eq!(a_lever, vec![(939, 0.6)]);
    assert_eq!(o_lever, vec![(939, 0.6)]);

    // 6. Stone button presses (sound only to Observer), then releases after 20 ticks
    // (sound to BOTH Actor and Observer).
    use_block(&mut actor, button_pos, 1, 6);
    let a_on = collect_for(&mut actor, Duration::from_millis(REACTION_MS));
    let o_on = collect_for(&mut obs, Duration::from_millis(REACTION_MS));
    // The release may already be among these on a slow machine.
    assert!(
        !a_on
            .iter()
            .filter(|p| p.id == play::clientbound::SOUND)
            .any(|p| decode_sound_id_and_pitch(&p.body) == (1602, 1.0)),
        "the client of the actor makes this sound itself"
    );
    assert!(
        o_on.iter()
            .filter(|p| p.id == play::clientbound::SOUND)
            .any(|p| decode_sound_id_and_pitch(&p.body) == (1602, 1.0))
    );
    // The release comes 20 ticks later; on a busy machine ticks take longer,
    // so both clients are read until it arrived, for at most the limit.
    let released_sound = |p: &Packet| {
        p.id == play::clientbound::SOUND && decode_sound_id_and_pitch(&p.body) == (1601, 1.0)
    };
    let released_block = |p: &Packet| {
        p.id == play::clientbound::BLOCK_UPDATE && {
            let (pos, state) = decode_block_update(&p.body);
            pos == button_pos
                && state == ids["minecraft:stone_button[face=floor,facing=north,powered=false]"]
        }
    };
    // Both clients are read in turn, so that neither stops answering
    // keep-alives while the other is waited for.
    let mut heard = a_on.iter().any(released_sound);
    let mut seen = o_on.iter().any(released_block);
    let deadline = std::time::Instant::now() + WAIT_LIMIT;
    // Kept so a failure says what the observer did get (issue #210).
    let mut obs_seen = Vec::new();
    while !(heard && seen) && std::time::Instant::now() < deadline {
        let reaction = Duration::from_millis(REACTION_MS);
        heard |= collect_for(&mut actor, reaction).iter().any(released_sound);
        let got = collect_for(&mut obs, reaction);
        seen |= got.iter().any(released_block);
        obs_seen.extend(got.iter().map(|p| {
            if p.id == play::clientbound::BLOCK_UPDATE {
                format!("block_update{:?}", decode_block_update(&p.body))
            } else {
                format!("0x{:02x}", p.id)
            }
        }));
    }
    assert!(heard, "actor must hear stone button release");
    assert!(
        seen,
        "observer must see stone button release; got {} packets: {:?}",
        obs_seen.len(),
        obs_seen.iter().rev().take(40).collect::<Vec<_>>()
    );

    drop(actor);
    drop(obs);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
