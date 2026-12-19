//! Real-connection loopback tests for visible players: sneaking flags/pose,
//! arm swing (`PUNCH` and `Use Item On`), live and late-joiner held items &
//! worn armor (`Set Equipment`), and skin layers / dominant hand.

use super::*;
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::encode_slot;

const APPEARANCE_REGISTRIES_REPORT: &str = r#"{
  "minecraft:item": { "entries": {
    "minecraft:air": { "protocol_id": 0 },
    "minecraft:stone": { "protocol_id": 1 },
    "minecraft:diamond_sword": { "protocol_id": 10 },
    "minecraft:shield": { "protocol_id": 11 },
    "minecraft:iron_boots": { "protocol_id": 12 },
    "minecraft:iron_leggings": { "protocol_id": 13 },
    "minecraft:iron_chestplate": { "protocol_id": 14 },
    "minecraft:iron_helmet": { "protocol_id": 15 }
  } },
  "minecraft:data_component_type": { "entries": {} },
  "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
  "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
  "minecraft:entity_type": { "entries": {
    "minecraft:item": { "protocol_id": 1 },
    "minecraft:player": { "protocol_id": 2 }
  } },
  "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } }
}"#;

fn put_creative(
    client: &mut Client,
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
    slot: i16,
    item: &str,
) {
    let mut body = slot.to_be_bytes().to_vec();
    let stack = ItemStack::try_new(item, 1, 64).expect("stack");
    encode_slot(&Some(stack), ids, dynamic, &mut body).expect("encode");
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &body);
}

#[test]
fn onlookers_see_sneak_swing_held_items_armor_and_skin_layers_live_and_on_join() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let manifest = dir.join("registries.toml");
    let table = dir.join("chunk-registry.json");
    let report = dir.join("registries.json");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    std::fs::write(&table, registry_table()).expect("table");
    std::fs::write(&report, APPEARANCE_REGISTRIES_REPORT).expect("report");

    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items dir");
    for name in [
        "stone",
        "diamond_sword",
        "shield",
        "iron_boots",
        "iron_leggings",
        "iron_chestplate",
        "iron_helmet",
    ] {
        std::fs::write(
            items.join(format!("{name}.json")),
            r#"{"components":{"minecraft:max_stack_size":64}}"#,
        )
        .expect("item");
    }

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.game_mode = crate::server::join::GameMode::Creative;
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 4;
    config.motd = "vis-test".to_owned();

    let shutdown = Arc::new(AtomicBool::new(false));
    let (bound_tx, bound_rx) = mpsc::channel();
    let thread = {
        let shutdown = Arc::clone(&shutdown);
        thread::spawn(move || {
            run(config, shutdown, None, move |addr| {
                let _ = bound_tx.send(addr);
            })
        })
    };
    let address = bound_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("bind");
    let server = TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: None,
    };

    let mut actor = join_playing(server.address, "Actor");
    let mut watcher = join_playing(server.address, "Watcher");
    receive_until(&mut actor, play::clientbound::CHUNK_BATCH_FINISHED);
    receive_until(&mut watcher, play::clientbound::CHUNK_BATCH_FINISHED);
    let _ = receive_until(&mut watcher, play::clientbound::ADD_ENTITY);
    // Initial spawn metadata arrives right after ADD_ENTITY (default main_hand=1 omitted, skin=0x7f).
    let spawn_meta = receive_until(&mut watcher, play::clientbound::SET_ENTITY_DATA);
    assert!(spawn_meta.body.ends_with(&[0x10, 0x00, 0x7f, 0xff]));

    // 1. Update skin layers to 0x35 and main_hand to Left (0) via Play Client Information.
    let mut ci = Vec::new();
    put_string("en_us", &mut ci);
    ci.extend_from_slice(&[8, 0, 1, 0x35, 0, 0, 1, 0]);
    actor.send(play::serverbound::CLIENT_INFORMATION, &ci);
    let skin_meta = receive_until(&mut watcher, play::clientbound::SET_ENTITY_DATA);
    assert!(
        skin_meta
            .body
            .ends_with(&[0x0f, 0x2a, 0x00, 0x10, 0x00, 0x35, 0xff])
    );

    // 2. Sneak ON and OFF via Player Input.
    actor.send(play::serverbound::PLAYER_INPUT, &[0x20]);
    let snk_on = receive_until(&mut watcher, play::clientbound::SET_ENTITY_DATA);
    assert!(
        snk_on
            .body
            .ends_with(&[0x00, 0x00, 0x02, 0x06, 0x14, 0x05, 0xff])
    );
    actor.send(play::serverbound::PLAYER_INPUT, &[0x00]);
    let snk_off = receive_until(&mut watcher, play::clientbound::SET_ENTITY_DATA);
    assert!(
        snk_off
            .body
            .ends_with(&[0x00, 0x00, 0x00, 0x06, 0x14, 0x00, 0xff])
    );

    // 3. Punch -> Swing Animation (packet 123, hand=0, type=1, duration=6).
    actor.send(play::serverbound::PUNCH, &[]);
    let swing = receive_until(&mut watcher, play::clientbound::SWING_ANIMATION);
    assert!(swing.body.ends_with(&[0x00, 0x01, 0x06]));

    // 4. Equip mainhand, offhand, and all 4 armor slots -> Set Equipment (packet 104).
    let ids =
        ProtocolIds::from_json_str(std::path::Path::new("r.json"), APPEARANCE_REGISTRIES_REPORT)
            .expect("ids");
    let dynamic = DynamicRegistryIds::default();
    put_creative(&mut actor, &ids, &dynamic, 36, "minecraft:diamond_sword");
    put_creative(&mut actor, &ids, &dynamic, 45, "minecraft:shield");
    put_creative(&mut actor, &ids, &dynamic, 8, "minecraft:iron_boots");
    put_creative(&mut actor, &ids, &dynamic, 7, "minecraft:iron_leggings");
    put_creative(&mut actor, &ids, &dynamic, 6, "minecraft:iron_chestplate");
    put_creative(&mut actor, &ids, &dynamic, 5, "minecraft:iron_helmet");
    let eq = receive_until(&mut watcher, play::clientbound::SET_EQUIPMENT);
    assert_eq!(eq.id, play::clientbound::SET_EQUIPMENT);

    // 5. Switch hotbar to empty slot 1 -> Set Equipment clears mainhand slot 0 (ends with [0x00, 0x00]).
    actor.send(play::serverbound::SET_CARRIED_ITEM, &1i16.to_be_bytes());
    let eq_clear = receive_until(&mut watcher, play::clientbound::SET_EQUIPMENT);
    assert!(eq_clear.body.ends_with(&[0x00, 0x00]));

    // 6. Late joiner sees Actor's sneaking pose, skin layers, and worn armor immediately on spawn.
    actor.send(play::serverbound::PLAYER_INPUT, &[0x20]);
    let _ = receive_until(&mut watcher, play::clientbound::SET_ENTITY_DATA);
    let mut late = join_playing(server.address, "Late");
    let mut saw_actor_meta = false;
    let mut saw_actor_eq = false;
    for _ in 0..80 {
        let pkt = late.receive();
        if pkt.id == play::clientbound::SET_ENTITY_DATA
            && pkt.body.ends_with(&[
                0x00, 0x00, 0x02, 0x06, 0x14, 0x05, 0x0f, 0x2a, 0x00, 0x10, 0x00, 0x35, 0xff,
            ])
        {
            saw_actor_meta = true;
        }
        if pkt.id == play::clientbound::SET_EQUIPMENT {
            saw_actor_eq = true;
        }
        if saw_actor_meta && saw_actor_eq {
            break;
        }
    }
    assert!(
        saw_actor_meta,
        "late joiner must receive sneak + skin metadata"
    );
    assert!(
        saw_actor_eq,
        "late joiner must receive worn armor equipment"
    );

    drop(actor);
    drop(watcher);
    drop(late);
    drop(server);
}
