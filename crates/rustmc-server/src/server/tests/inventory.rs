//! What a player owns and how they are, across a restart of the server.
//!
//! Why: losing items at a restart is the worst thing a server can do.

use super::*;
use crate::item::ItemStack;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::{decode_slot, encode_slot};

fn ids() -> (ProtocolIds, DynamicRegistryIds) {
    let path = std::path::Path::new("r.json");
    let manifest = crate::registry_manifest::parse(MANIFEST).expect("manifest");
    (
        ProtocolIds::from_json_str(path, REGISTRIES_REPORT).expect("ids"),
        DynamicRegistryIds::from_manifest(&manifest),
    )
}

/// The slots of a Set Container Content packet, the cursor last.
fn slots(packet: &Packet) -> Vec<Option<ItemStack>> {
    let (ids, dynamic) = ids();
    let mut rest = packet.body.as_slice();
    let mut number = || {
        let (value, n) = read_varint(rest).unwrap().unwrap();
        rest = &rest[n..];
        value
    };
    assert_eq!(number(), 0, "player window");
    number(); // state id
    assert_eq!(number(), 46);
    let slots: Vec<_> = (0..=46)
        .map(|_| {
            let (stack, n) = decode_slot(rest, &ids, &dynamic).expect("slot");
            rest = &rest[n..];
            stack
        })
        .collect();
    assert!(rest.is_empty());
    slots
}

#[test]
fn items_the_selected_slot_and_health_survive_a_restart() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Keeper"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Keeper","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");
    {
        let server = start_in(&dir, false, None);
        let mut client = join_playing(server.address, "Keeper");
        let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
        assert!(slots(&content).iter().all(Option::is_none), "starts empty");
        run_command(&mut client, "give @s stone 70");
        receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
        let mut off_hand = 45i16.to_be_bytes().to_vec();
        let (ids, dynamic) = ids();
        let dirt = ItemStack::try_new("minecraft:dirt", 9, 64).expect("dirt");
        encode_slot(&Some(dirt), &ids, &dynamic, &mut off_hand).expect("slot");
        client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &off_hand);
        client.send(play::serverbound::SET_CARRIED_ITEM, &3i16.to_be_bytes());
        run_command(&mut client, "gamemode survival");
        // A fall of eight blocks costs five points.
        run_command(&mut client, "tp @s 0.5 100 0.5");
        receive_until(&mut client, play::clientbound::PLAYER_POSITION);
        let mut confirmation = vec![2];
        for value in [0.5f64, 100.0, 0.5] {
            confirmation.extend(value.to_be_bytes());
        }
        confirmation.extend([0u8; 8]);
        client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirmation);
        move_to(&mut client, [0.5, 100.0, 0.5], false);
        move_to(&mut client, [0.5, 92.0, 0.5], true);
        let hurt = receive_until(&mut client, play::clientbound::SET_HEALTH);
        assert_eq!(hurt.body[..4], 15f32.to_be_bytes());
        drop(client);
        wait_for_online(server.address, 0);
    }
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Keeper");
    let held = receive_until(&mut client, play::clientbound::SET_HELD_SLOT);
    assert_eq!(held.body, [3]);
    let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    let found: Vec<(usize, String, u16)> = slots(&content)
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let stack = stack.as_ref()?;
            Some((slot, stack.item().to_owned(), stack.count()))
        })
        .collect();
    assert_eq!(
        found,
        [
            (36, "minecraft:stone".to_owned(), 64),
            (37, "minecraft:stone".to_owned(), 6),
            (45, "minecraft:dirt".to_owned(), 9),
        ]
    );
    let health = receive_until(&mut client, play::clientbound::SET_HEALTH);
    let left = f32::from_be_bytes(health.body[..4].try_into().expect("health"));
    assert!((15.0..20.0).contains(&left), "still hurt: {left}");
}

#[test]
fn dropped_items_send_full_components_and_creative_drop_throws_with_limit() {
    use crate::item::ItemComponents;
    use crate::protocol::entity_spawn::METADATA_TERMINATOR;

    let server = start(false, None);
    let mut client = join_playing(server.address, "Dropper");
    // Wait until chunks around spawn have been sent so item entities are visible.
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    client.send(
        play::serverbound::CHUNK_BATCH_RECEIVED,
        &20.0f32.to_be_bytes(),
    );

    let (ids, dynamic) = ids();
    let sword = ItemStack::try_new("minecraft:diamond_sword", 1, 1)
        .expect("sword")
        .with_components(
            ItemComponents::new()
                .with_damage(12)
                .with_custom_name("Blade")
                .with_enchantment("minecraft:sharpness", 5)
                .expect("sharpness"),
        )
        .expect("components");

    // #178 + #177: creative drop (slot -1) throws the stack, and its entity
    // metadata carries every component.
    let mut drop_sword = (-1i16).to_be_bytes().to_vec();
    encode_slot(&Some(sword), &ids, &dynamic, &mut drop_sword).expect("slot");
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &drop_sword);

    let spawn = receive_until(&mut client, play::clientbound::ADD_ENTITY);
    let (entity_id, _) = read_varint(&spawn.body).unwrap().unwrap();
    let meta = receive_until(&mut client, play::clientbound::SET_ENTITY_DATA);
    let mut rest = meta.body.as_slice();
    let (meta_id, n) = read_varint(rest).unwrap().unwrap();
    assert_eq!(meta_id, entity_id);
    rest = &rest[n..];
    assert_eq!(rest[0], 8); // item entity stack metadata index
    assert_eq!(rest[1], 7); // Slot metadata type
    let (decoded, consumed) = decode_slot(&rest[2..], &ids, &dynamic).expect("slot");
    let decoded = decoded.expect("dropped sword");
    assert_eq!(decoded.item(), "minecraft:diamond_sword");
    assert_eq!(decoded.count(), 1);
    assert_eq!(decoded.components().damage(), Some(12));
    assert_eq!(decoded.components().custom_name(), Some("Blade"));
    assert_eq!(
        decoded
            .components()
            .enchantments()
            .get("minecraft:sharpness"),
        Some(&5)
    );
    assert_eq!(&rest[2 + consumed..], &[METADATA_TERMINATOR]);

    // #178 throttle: sending 80 more creative drops immediately cannot exceed
    // 74 total in the initial burst (1 already sent above -> at most 73 more).
    let stone = ItemStack::try_new("minecraft:stone", 1, 64).expect("stone");
    let mut drop_stone = (-1i16).to_be_bytes().to_vec();
    encode_slot(&Some(stone), &ids, &dynamic, &mut drop_stone).expect("slot");
    for _ in 0..80 {
        client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &drop_stone);
    }
    // Read until no item has spawned for a while: a busy machine sends the
    // burst more slowly than a fixed window allows.
    let started = std::time::Instant::now();
    let quiet = Duration::from_millis(400).mul_f64(time_scale());
    let mut spawned = 0usize;
    let mut last_spawn = started;
    client
        .stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .expect("timeout");
    while last_spawn.elapsed() < quiet && started.elapsed() < Duration::from_secs(10) {
        if let Some(packet) = try_receive(&mut client)
            && packet.id == play::clientbound::ADD_ENTITY
        {
            spawned += 1;
            last_spawn = std::time::Instant::now();
        }
    }
    // 1 already dropped + 73 in the burst. While the burst is read the
    // counter decays one per tick: official 26.3 then allows one drop after
    // the first tick and one per CREATIVE_DROP_COST ticks (docs/PROVENANCE.md).
    // The server runs at most TICKS_PER_SECOND ticks a second.
    let ticks =
        started.elapsed().as_millis() as u64 * crate::server::game::TICKS_PER_SECOND / 1000 + 1;
    let recovered = 1 + (ticks / u64::from(crate::server::game::CREATIVE_DROP_COST)) as usize;
    assert!(
        (73..=73 + recovered).contains(&spawned),
        "expected throttled burst of 73 (+{recovered} recovered), got {spawned}"
    );
}

fn try_receive(client: &mut Client) -> Option<Packet> {
    let mut buf = [0u8; 4096];
    loop {
        if let Some(packet) = client.decoder.next_packet().ok().flatten() {
            return Some(packet);
        }
        match client.stream.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => {
                client.decoder.push(&buf[..n]).ok()?;
            }
            Err(_) => return None,
        }
    }
}

#[test]
fn what_the_cursor_holds_drops_at_death() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Holder"));
    std::fs::write(
        dir.join("ops.json"),
        format!(r#"[{{"uuid":"{uuid}","name":"Holder","level":4,"bypassesPlayerLimit":false}}]"#),
    )
    .expect("ops");
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Holder");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    run_command(&mut client, "give @s stone 5");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_SLOT);
    run_command(&mut client, "gamemode survival");
    // A left click on the first hotbar slot, with no claims about the result.
    let mut click = vec![0, 0];
    click.extend(36i16.to_be_bytes());
    click.extend([0, 0, 0, 0]);
    client.send(play::serverbound::CONTAINER_CLICK, &click);
    let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    let cursor = slots(&content)[46].clone().expect("on the cursor");
    assert_eq!((cursor.item(), cursor.count()), ("minecraft:stone", 5));

    run_command(&mut client, "tp @s 0.5 130 0.5");
    receive_until(&mut client, play::clientbound::PLAYER_POSITION);
    let mut confirmation = vec![2];
    for value in [0.5f64, 130.0, 0.5] {
        confirmation.extend(value.to_be_bytes());
    }
    confirmation.extend([0u8; 8]);
    client.send(play::serverbound::ACCEPT_TELEPORTATION, &confirmation);
    for step in 0..4 {
        let y = 130.0 - 9.0 * f64::from(step);
        move_to(&mut client, [0.5, y, 0.5], step == 3);
    }
    receive_until(&mut client, play::clientbound::PLAYER_COMBAT_KILL);
    receive_until(&mut client, play::clientbound::ADD_ENTITY);
    client.send(play::serverbound::CLIENT_COMMAND, &[0]);
    let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    assert!(slots(&content).iter().all(Option::is_none));
}

#[test]
fn a_creative_player_fills_the_crafting_grid_directly() {
    let server = start(false, None);
    let mut client = join_playing(server.address, "Crafter");
    receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    let (ids, dynamic) = ids();
    let stone = ItemStack::try_new("minecraft:stone", 3, 64).expect("stone");
    let mut put = 2i16.to_be_bytes().to_vec();
    encode_slot(&Some(stone.clone()), &ids, &dynamic, &mut put).expect("slot");
    client.send(play::serverbound::SET_CREATIVE_MODE_SLOT, &put);
    // A click outside without a cursor changes nothing; the wrong state
    // number makes the server send the whole window.
    let mut click = vec![0, 0];
    click.extend((-999i16).to_be_bytes());
    click.extend([0, 0, 0, 0]);
    client.send(play::serverbound::CONTAINER_CLICK, &click);
    let content = receive_until(&mut client, play::clientbound::CONTAINER_SET_CONTENT);
    assert_eq!(slots(&content)[2], Some(stone));
}

/// Copies a world as a crash would leave it: with whatever is on the disk.
pub(super) fn copy_world(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("dir");
    for entry in std::fs::read_dir(from).expect("read") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_world(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

/// How many of `item` a file holds for `name`.
fn saved_count(world: &std::path::Path, name: &str, item: &str) -> u32 {
    let saved = crate::storage::world_files::WorldFiles::new(world)
        .load_player(&offline_uuid(name), |_| Some(64))
        .expect("load")
        .expect("saved");
    let stacks = saved.inventory.slots().iter().flatten();
    stacks
        .filter(|stack| stack.item() == item)
        .map(|stack| u32::from(stack.count()))
        .sum()
}

#[test]
fn after_a_crash_blocks_inventories_and_the_cursor_agree() {
    let dir = temp_dir();
    let crashed = temp_dir();
    let guard = (TempDir(dir.clone()), TempDir(crashed.clone()));
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Builder"));
    let ops =
        format!(r#"[{{"uuid":"{uuid}","name":"Builder","level":4,"bypassesPlayerLimit":false}}]"#);
    std::fs::write(dir.join("ops.json"), &ops).expect("ops");
    let top = crate::server::world::flat::SURFACE_Y;
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Builder");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    run_command(&mut client, "gamemode survival");
    run_command(&mut client, "give @s stone 10");
    run_command(&mut client, "give @s dirt 7");
    move_to(&mut client, [0.5, f64::from(top), 0.5], true);
    client.send(
        play::serverbound::USE_ITEM_ON,
        &use_item_on((2, top - 1, 0), 1, 1),
    );
    receive_until(&mut client, play::clientbound::BLOCK_CHANGED_ACK);
    // The dirt goes onto the cursor and stays there.
    let mut click = Vec::new();
    put_varint(0, &mut click); // window
    put_varint(0, &mut click); // state
    click.extend(37i16.to_be_bytes());
    click.push(0); // left button
    put_varint(0, &mut click); // pick up
    put_varint(0, &mut click); // no changed slots claimed
    click.push(0); // no cursor claimed
    client.send(play::serverbound::CONTAINER_CLICK, &click);
    // Two answers from the game loop: the tick with the click is over.
    for _ in 0..2 {
        run_command(&mut client, "version");
        while !next_message(&mut client).starts_with("RustMC") {}
        std::thread::sleep(Duration::from_millis(60));
    }
    copy_world(&dir.join("world"), &crashed.join("world"));
    std::fs::write(crashed.join("ops.json"), &ops).expect("ops");

    // It is stopped again at once: its first save takes in the journal.
    drop(start_in(&crashed, false, None));
    let world = crashed.join("world");
    assert_eq!(saved_count(&world, "Builder", "minecraft:stone"), 9);
    assert_eq!(
        saved_count(&world, "Builder", "minecraft:dirt"),
        7,
        "the stack on the cursor is not lost"
    );
    let tables =
        crate::chunk_adapter::RegistryTables::from_provisioned(&registry_table()).expect("tables");
    let column = crate::storage::world_files::WorldFiles::new(&world)
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved");
    assert_eq!(
        column.get(2, top, 0),
        Some(crate::server::world::flat::Block::Stone as u32),
        "the block the tenth stone became"
    );
    drop((client, server, guard));
}

#[test]
fn a_thrown_item_is_still_there_after_a_crash_and_after_a_stop() {
    use crate::discovery_java::actions::{PlayerAction, PlayerActionStatus, encode_player_action};
    use crate::storage::entities::GroundItem;
    let dir = temp_dir();
    let crashed = temp_dir();
    let guard = (TempDir(dir.clone()), TempDir(crashed.clone()));
    std::fs::create_dir_all(&dir).expect("dir");
    let uuid = crate::net::identity::uuid_text(&offline_uuid("Thrower"));
    let ops =
        format!(r#"[{{"uuid":"{uuid}","name":"Thrower","level":4,"bypassesPlayerLimit":false}}]"#);
    std::fs::write(dir.join("ops.json"), &ops).expect("ops");
    let top = crate::server::world::flat::SURFACE_Y;
    let server = start_in(&dir, false, None);
    let mut client = join_playing(server.address, "Thrower");
    receive_until(&mut client, play::clientbound::CHUNK_BATCH_FINISHED);
    run_command(&mut client, "gamemode survival");
    run_command(&mut client, "give @s stone 10");
    move_to(&mut client, [8.5, f64::from(top), 8.5], true);
    let throw = encode_player_action(&PlayerAction {
        status: PlayerActionStatus::DropItemStack,
        pos: (0, 0, 0),
        face: 0,
        sequence: 0,
    });
    client.send(play::serverbound::PLAYER_ACTION, &throw);
    let spawned = receive_until(&mut client, play::clientbound::ADD_ENTITY);
    let uuid_of = |spawn: &Packet| {
        let (_, start) = read_varint(&spawn.body).unwrap().unwrap();
        spawn.body[start..start + 16].to_vec()
    };
    let thrown = uuid_of(&spawned);
    // Two answers from the game loop: the tick with the throw is over.
    for _ in 0..2 {
        run_command(&mut client, "version");
        while !next_message(&mut client).starts_with("RustMC") {}
        std::thread::sleep(Duration::from_millis(60));
    }
    copy_world(&dir.join("world"), &crashed.join("world"));
    std::fs::write(crashed.join("ops.json"), &ops).expect("ops");
    drop((client, server));

    for folder in [&crashed, &dir] {
        // Started twice: from the journal or the files, then from the files.
        for _ in 0..2 {
            let server = start_in(folder, false, None);
            let mut client = join_playing(server.address, "Thrower");
            let spawned = receive_until(&mut client, play::clientbound::ADD_ENTITY);
            assert_eq!(uuid_of(&spawned), thrown);
            drop((client, server));
            let world = folder.join("world");
            assert_eq!(saved_count(&world, "Thrower", "minecraft:stone"), 0);
            let files = crate::storage::world_files::WorldFiles::new(&world);
            let saved = files.load_entities((0, 0)).expect("load").expect("saved");
            let items: Vec<GroundItem> = saved
                .iter()
                .filter_map(|tag| GroundItem::read(tag, (0, 0), |_| Some(64)))
                .collect();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].stack.count(), 10);
        }
    }
    drop(guard);
}

#[test]
fn an_item_that_moved_or_vanished_before_a_crash_is_not_doubled() {
    use crate::storage::entities::GroundItem;
    use crate::storage::journal::{Edit, Journal};
    let dir = temp_dir();
    let guard = TempDir(dir.clone());
    std::fs::create_dir_all(&dir).expect("dir");
    let files = crate::storage::world_files::WorldFiles::new(&dir.join("world"));
    let item = |id: u8, x: f64| {
        let stack = ItemStack::try_new("minecraft:stone", 3, 64).expect("stone");
        GroundItem::new([id; 16], stack, [x, 70.0, 8.5], [0.0; 3], 0)
    };
    let (moved, vanished, stayed) = (item(1, 15.5), item(2, 4.5), item(3, 5.5));
    let saved = [&moved, &vanished, &stayed].map(GroundItem::tag).to_vec();
    let chunks = std::collections::BTreeMap::from([((0, 0), saved)]);
    files
        .save_ground_items(chunks, |_, _| false, 0)
        .expect("save");
    let (mut journal, _) = Journal::open(&files.journal_directory()).expect("journal");
    let record = |uuid, chunk, tag| Edit::Item {
        uuid,
        chunk,
        saved_in: Some((0, 0)),
        tag,
    };
    for edit in [
        record(moved.uuid, (1, 0), Some(item(1, 16.5).tag())),
        record(vanished.uuid, (0, 0), None),
    ] {
        journal.append(&edit).expect("append");
    }
    journal.sync().expect("sync");
    drop(journal);

    drop(start_in(&dir, false, None));
    let ids = |chunk| -> Vec<u8> {
        let entities = files.load_entities(chunk).expect("load").expect("saved");
        let read = |tag| GroundItem::read(tag, chunk, |_| Some(64)).expect("item");
        entities.iter().map(|tag| read(tag).uuid[0]).collect()
    };
    assert_eq!(ids((0, 0)), [3]);
    assert_eq!(ids((1, 0)), [1]);
    drop(guard);
}
