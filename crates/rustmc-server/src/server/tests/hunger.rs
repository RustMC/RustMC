//! Real-connection loopback tests for Part 2 hunger, saturation, exhaustion,
//! difficulty broadcasts, fast healing, and player.dat persistence.

use super::*;

fn decode_set_health(body: &[u8]) -> (f32, u32, f32) {
    let health = f32::from_be_bytes(body[0..4].try_into().expect("health"));
    let (food, n) = read_varint(&body[4..]).expect("varint").expect("food");
    let saturation = f32::from_be_bytes(body[4 + n..8 + n].try_into().expect("saturation"));
    (health, food, saturation)
}

fn send_player_command(client: &mut Client, entity_id: u32, action: u32) {
    let mut body = Vec::new();
    put_varint(entity_id, &mut body);
    put_varint(action, &mut body);
    put_varint(0, &mut body);
    client.send(play::serverbound::PLAYER_COMMAND, &body);
}

fn send_command(client: &mut Client, command: &str) {
    let mut body = Vec::new();
    put_string(command, &mut body);
    client.send(play::serverbound::CHAT_COMMAND, &body);
}

fn start_with_config(config: ServerConfig) -> TestServer {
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
    TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: None,
    }
}

#[test]
fn survival_hunger_drains_on_sprint_heals_fast_changes_difficulty_and_persists() {
    let dir = temp_dir();
    let _cleanup = TempDir(dir.clone());
    let manifest = dir.join("registries.toml");
    let table = dir.join("chunk-registry.json");
    let report = dir.join("registries.json");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    std::fs::write(&table, registry_table()).expect("table");
    std::fs::write(&report, REGISTRIES_REPORT).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items dir");
    std::fs::write(
        items.join("stone.json"),
        r#"{"components":{"minecraft:max_stack_size":64}}"#,
    )
    .expect("stone item");

    let ops_path = dir.join("ops.json");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Runner"));
    std::fs::write(
        &ops_path,
        format!(r#"[{{"uuid":"{uuid}","name":"Runner","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.game_mode = crate::server::join::GameMode::Survival;
    config.ops_file = ops_path;
    config.generation_workers = 2;
    config.world_dir = dir.join("world");
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 4;
    config.motd = "hunger-test".to_owned();

    let generator = crate::world::Generator::new(0);
    let spawn_y = f64::from(crate::server::world::terrain::surface_y(generator, 0, 0));

    // 1. Start server, join as Runner, verify Change Difficulty + sprint exhaustion + fast heal.
    let saved_state = {
        let server = start_with_config(config.clone());
        let mut client = join_playing(server.address, "Runner");
        let diff_join = receive_until(&mut client, play::clientbound::CHANGE_DIFFICULTY);
        assert_eq!(diff_join.body, vec![1, 0], "default difficulty is Easy");

        // Switch to Normal via /difficulty normal and confirm broadcast.
        send_command(&mut client, "difficulty normal");
        let diff = receive_until(&mut client, play::clientbound::CHANGE_DIFFICULTY);
        assert_eq!(diff.body, vec![2, 0], "difficulty updated to Normal");

        // Settle on ground, start sprinting, and sprint 50m (5.0 exhaustion -> drains 1 saturation: 5.0 -> 4.0).
        // Under vanilla's Set Health send rule, saturation 5.0 -> 4.0 does not send a packet on its own;
        // taking fall damage immediately sends Set Health carrying the updated saturation (4.0).
        move_to(&mut client, [0.5, spawn_y, 0.5], true);
        send_player_command(&mut client, 1, 1); // START_SPRINTING
        let mut x = 0.5;
        for _ in 0..10 {
            x += 5.0;
            move_to(&mut client, [x, spawn_y, 0.5], true);
        }
        send_player_command(&mut client, 1, 2); // STOP_SPRINTING
        thread::sleep(Duration::from_millis(120).mul_f64(time_scale())); // allow tick to drain 4.0 exhaustion (sat 5 -> 4)

        // Take 2 HP fall damage (5-block fall); Set Health confirms sat=4.0 and hp=18.0.
        move_to(&mut client, [x, spawn_y + 5.0, 0.5], false);
        move_to(&mut client, [x, spawn_y, 0.5], true);
        let hurt = receive_until(&mut client, play::clientbound::SET_HEALTH);
        let (hp_hurt, food_hurt, sat_hurt) = decode_set_health(&hurt.body);
        assert_eq!(hp_hurt, 18.0);
        assert_eq!(food_hurt, 20);
        assert_eq!(sat_hurt, 4.0, "50m sprint drained 1 saturation");

        // Wait for two fast-heal steps (10 ticks each): 18.0 -> 18.667 (sat 4->3) -> 19.167 (sat 3->2).
        let healed = receive_until(&mut client, play::clientbound::SET_HEALTH);
        let (hp_healed, _, _) = decode_set_health(&healed.body);
        assert!(
            hp_healed > 18.5 && hp_healed < 19.0,
            "fast heal #1 with sat=4.0 heals 4/6 HP, got {hp_healed}"
        );
        let healed2 = receive_until(&mut client, play::clientbound::SET_HEALTH);
        let (hp_healed2, food2, sat2) = decode_set_health(&healed2.body);
        assert!(
            hp_healed2 > 19.0 && hp_healed2 < 19.5,
            "fast heal #2 with sat=3.0 heals 3/6 HP, got {hp_healed2}"
        );
        assert_eq!(food2, 20);
        assert_eq!(sat2, 3.0);
        drop(client);
        drop(server);
        (hp_healed2, food2)
    };

    // 2. Restart server and confirm food, saturation and health persisted in player.dat.
    let server2 = start_with_config(config);
    let mut client2 = join_playing(server2.address, "Runner");
    let restored = receive_until(&mut client2, play::clientbound::SET_HEALTH);
    let (hp_r, food_r, sat_r) = decode_set_health(&restored.body);
    assert!((hp_r - saved_state.0).abs() < 1e-4);
    assert_eq!(food_r, saved_state.1);
    assert!(
        sat_r <= 3.0,
        "persisted saturation should reflect drain, got {sat_r}"
    );
    drop(client2);
    drop(server2);
}
