//! End-to-end tests of signs over real loopback connections: the editor, who
//! may write, what others see, and what is left after a crash.
//!
//! Why: the text of a sign goes from one client to all others and into the
//! world.

use super::*;
use crate::java_wire::{pack_block_position, put_string};
use crate::server::world::flat::SURFACE_Y;
use crate::storage::journal::{BlockEdit, Edit, Journal};
use crate::storage::nbt::{Tag, parse_network};
use crate::storage::signs::{Sign, SignKind, Signs};
use crate::storage::world_files::WorldFiles;

const SIGN: (i32, i32, i32) = (2, SURFACE_Y, 0);
const SIGN_TYPE: u32 = 7;

/// The flat world's blocks and a sign in all its rotations.
fn sign_table() -> serde_json::Value {
    let mut table: serde_json::Value = serde_json::from_str(&registry_table()).expect("table");
    let first = table["block_state_count"].as_u64().expect("count");
    for rotation in 0..16 {
        let name = format!("minecraft:oak_sign[rotation={rotation},waterlogged=false]");
        table["block_states"][name] = (first + rotation).into();
    }
    table["block_states"]["minecraft:oak_sign"] = first.into();
    table["block_states"]["minecraft:chest"] = (first + 16).into();
    table["block_state_count"] = (first + 17).into();
    table
}

fn start_with_signs(dir: &std::path::Path) -> TestServer {
    std::fs::create_dir_all(dir).expect("dir");
    let op = |name| {
        let uuid = crate::net::identity::uuid_text(&offline_uuid(name));
        serde_json::json!({"uuid": uuid, "name": name, "level": 4, "bypassesPlayerLimit": false})
    };
    let ops = serde_json::json!([op("Writer"), op("Reader")]);
    std::fs::write(dir.join("ops.json"), ops.to_string()).expect("ops");
    start_in_with(dir, false, None, |config| {
        std::fs::write(dir.join("registry-table.json"), sign_table().to_string()).expect("table");
        let mut report: serde_json::Value =
            serde_json::from_str(REGISTRIES_REPORT).expect("report");
        let items = [("oak_sign", 1070), ("red_dye", 1085), ("honeycomb", 1530)];
        for (name, id) in items {
            report["minecraft:item"]["entries"][format!("minecraft:{name}")] =
                serde_json::json!({"protocol_id": id});
            std::fs::write(
                dir.join(format!("minecraft/components/item/{name}.json")),
                r#"{"components":{"minecraft:max_stack_size":16}}"#,
            )
            .expect("item");
        }
        report["minecraft:block_entity_type"] =
            serde_json::json!({"entries": {"minecraft:sign": {"protocol_id": SIGN_TYPE}}});
        std::fs::write(dir.join("registries.json"), report.to_string()).expect("report");
        config.game_mode = crate::server::join::GameMode::Survival;
    })
}

fn update((x, y, z): (i32, i32, i32), first_line: &str) -> Vec<u8> {
    let mut body = pack_block_position(x, y, z).to_be_bytes().to_vec();
    for line in [first_line, "", "", "4th"] {
        put_string(line, &mut body);
    }
    body.push(1);
    body
}

/// Waits for the next news about the sign and gives the front and the wax.
fn next_sign(client: &mut Client) -> (Tag, bool) {
    let packet = receive_until(client, play::clientbound::BLOCK_ENTITY_DATA);
    let (pos, rest) = packet.body.split_at(8);
    assert_eq!(
        pos,
        pack_block_position(SIGN.0, SIGN.1, SIGN.2).to_be_bytes()
    );
    let (kind, length) = read_varint(rest).unwrap().unwrap();
    assert_eq!(kind, SIGN_TYPE);
    let (tag, _) = parse_network(&rest[length..]).expect("NBT");
    let tag = tag.expect("data");
    let waxed = tag.get("is_waxed").and_then(Tag::as_i32) == Some(1);
    (tag.get("front_text").expect("front").clone(), waxed)
}

fn first_line(side: &Tag) -> &str {
    let lines = side.get("messages").and_then(Tag::as_list).expect("lines");
    lines[0].as_str().expect("plain text")
}

fn color(side: &Tag) -> &str {
    side.get("color").and_then(Tag::as_str).expect("color")
}

/// Whether the editor opened before the answer to the next command came.
fn editor_opened(client: &mut Client) -> bool {
    run_command(client, "version");
    loop {
        let packet = client.receive();
        answer_like_a_client(client, &packet);
        match packet.id {
            play::clientbound::OPEN_SIGN_EDITOR => return true,
            play::clientbound::SYSTEM_CHAT => {
                let message =
                    crate::protocol::chat::SystemChatMessagePacket::decode_payload(&packet.body)
                        .expect("system chat");
                if message.content().to_plain_text().starts_with("RustMC") {
                    return false;
                }
            }
            _ => {}
        }
    }
}

fn sign_tables() -> crate::chunk_adapter::RegistryTables {
    let table = sign_table().to_string();
    crate::chunk_adapter::RegistryTables::from_provisioned(&table).expect("tables")
}

fn written_sign() -> Sign {
    let mut sign = Sign::blank(SignKind::Sign);
    let empty = String::new;
    sign.front
        .write(["Hi".to_owned(), empty(), empty(), empty()]);
    sign
}

/// The journal records of a sign that was placed at [`SIGN`] and written on.
fn sign_records(tables: &crate::chunk_adapter::RegistryTables) -> [Edit; 2] {
    let (x, y, z) = SIGN;
    let state = tables.state("minecraft:oak_sign").expect("sign").id;
    [
        Edit::Block(BlockEdit { x, y, z, state }),
        Edit::Set {
            pos: SIGN,
            tag: written_sign().tag(SIGN),
        },
    ]
}

fn saved_signs(world: &std::path::Path) -> Signs {
    let tables = sign_tables();
    let column = WorldFiles::new(world)
        .load_column(0, 0, &tables)
        .expect("load")
        .expect("saved");
    column.signs().clone()
}

#[test]
fn a_sign_is_written_once_by_one_player_and_survives_a_crash() {
    let dir = temp_dir();
    let crashed = temp_dir();
    let guard = (TempDir(dir.clone()), TempDir(crashed.clone()));
    let server = start_with_signs(&dir);
    let mut writer = join_playing(server.address, "Writer");
    receive_until(&mut writer, play::clientbound::CHUNK_BATCH_FINISHED);
    move_to(&mut writer, [0.5, f64::from(SURFACE_Y), 0.5], true);
    let mut reader = join_playing(server.address, "Reader");
    receive_until(&mut reader, play::clientbound::CHUNK_BATCH_FINISHED);
    // The sign will face the writer, who looks south.
    move_to(&mut reader, [0.5, f64::from(SURFACE_Y), -0.5], true);

    // Placing it opens the editor for the one who did, and shows it blank.
    run_command(&mut writer, "give @s oak_sign 2");
    next_message(&mut writer);
    let below = (SIGN.0, SIGN.1 - 1, SIGN.2);
    writer.send(play::serverbound::USE_ITEM_ON, &use_item_on(below, 1, 1));
    assert_eq!(first_line(&next_sign(&mut writer).0), "");
    let opened = receive_until(&mut writer, play::clientbound::OPEN_SIGN_EDITOR);
    let mut expected = pack_block_position(SIGN.0, SIGN.1, SIGN.2)
        .to_be_bytes()
        .to_vec();
    expected.push(1);
    assert_eq!(opened.body, expected);
    assert_eq!(first_line(&next_sign(&mut reader).0), "");

    // Nobody else may write meanwhile, asked or not.
    reader.send(play::serverbound::USE_ITEM_ON, &use_item_on(SIGN, 4, 1));
    assert!(!editor_opened(&mut reader));
    reader.send(play::serverbound::SIGN_UPDATE, &update(SIGN, "mine"));
    writer.send(play::serverbound::SIGN_UPDATE, &update(SIGN, "§cHello§r"));
    assert_eq!(first_line(&next_sign(&mut writer).0), "Hello");
    assert_eq!(first_line(&next_sign(&mut reader).0), "Hello");
    // The editor was closed by that, so a second text is ignored. The dye is
    // the next news about the sign.
    writer.send(play::serverbound::SIGN_UPDATE, &update(SIGN, "again"));
    run_command(&mut reader, "give @s red_dye 1");
    next_message(&mut reader);
    reader.send(play::serverbound::USE_ITEM_ON, &use_item_on(SIGN, 4, 2));
    let (front, _) = next_sign(&mut writer);
    assert_eq!((first_line(&front), color(&front)), ("Hello", "red"));

    // Two answers from the game loop: the tick with the dye is over.
    for _ in 0..2 {
        assert!(!editor_opened(&mut reader));
        std::thread::sleep(Duration::from_millis(60));
    }
    super::inventory::copy_world(&dir.join("world"), &crashed.join("world"));
    drop(start_with_signs(&crashed));
    let signs = saved_signs(&crashed.join("world"));
    let front = signs[&SIGN].client_tag();
    let front = front.get("front_text").expect("front");
    assert_eq!((first_line(front), color(front)), ("Hello", "red"));

    // The dye is used up, so the hand is empty and the editor opens again;
    // honeycomb ends that for good.
    reader.send(play::serverbound::USE_ITEM_ON, &use_item_on(SIGN, 4, 3));
    assert!(editor_opened(&mut reader));
    reader.send(play::serverbound::SIGN_UPDATE, &update(SIGN, "Bye"));
    assert_eq!(first_line(&next_sign(&mut writer).0), "Bye");
    run_command(&mut reader, "give @s honeycomb 1");
    next_message(&mut reader);
    reader.send(play::serverbound::USE_ITEM_ON, &use_item_on(SIGN, 4, 4));
    assert!(next_sign(&mut writer).1, "waxed");
    reader.send(play::serverbound::USE_ITEM_ON, &use_item_on(SIGN, 4, 5));
    assert!(!editor_opened(&mut reader));

    // A sign that is broken takes its text with it.
    run_command(&mut writer, "gamemode creative");
    let dig = crate::discovery_java::actions::encode_player_action(
        &crate::discovery_java::actions::PlayerAction {
            status: crate::discovery_java::actions::PlayerActionStatus::StartedDigging,
            pos: SIGN,
            face: 1,
            sequence: 9,
        },
    );
    // The command may be handled in a later tick than a packet.
    next_message(&mut writer);
    writer.send(play::serverbound::PLAYER_ACTION, &dig);
    receive_until(&mut writer, play::clientbound::BLOCK_CHANGED_ACK);
    drop((writer, reader, server));
    assert!(saved_signs(&dir.join("world")).is_empty());
    drop(guard);
}

#[test]
fn a_player_who_walked_away_can_no_longer_write() {
    let dir = temp_dir();
    let guard = TempDir(dir.clone());
    let server = start_with_signs(&dir);
    let mut writer = join_playing(server.address, "Writer");
    receive_until(&mut writer, play::clientbound::CHUNK_BATCH_FINISHED);
    let near = [0.5, f64::from(SURFACE_Y), 0.5];
    move_to(&mut writer, near, true);
    run_command(&mut writer, "give @s oak_sign 1");
    next_message(&mut writer);
    let below = (SIGN.0, SIGN.1 - 1, SIGN.2);
    writer.send(play::serverbound::USE_ITEM_ON, &use_item_on(below, 1, 1));
    receive_until(&mut writer, play::clientbound::OPEN_SIGN_EDITOR);
    // Away for a moment and back again.
    move_to(&mut writer, [-8.5, near[1], 0.5], true);
    for _ in 0..2 {
        assert!(!editor_opened(&mut writer));
        std::thread::sleep(Duration::from_millis(60));
    }
    move_to(&mut writer, near, true);
    writer.send(play::serverbound::SIGN_UPDATE, &update(SIGN, "late"));
    assert!(!editor_opened(&mut writer));
    drop((writer, server));
    let signs = saved_signs(&dir.join("world"));
    assert!(!signs[&SIGN].front.has_text());
    drop(guard);
}

#[test]
fn a_chest_that_a_sign_replaced_does_not_come_back_after_a_crash() {
    use crate::storage::containers::ContainerData;
    use crate::storage::world_files::BlockEntitySaveView;
    let dir = temp_dir();
    let guard = TempDir(dir.clone());
    let tables = sign_tables();
    let files = WorldFiles::new(&dir.join("world"));
    let chest = tables.state("minecraft:chest").expect("chest").id;
    let mut column = crate::server::world::column::Column::filled(0, 0, tables.air_state(), 0);
    column.set(SIGN.0 as usize, SIGN.1, SIGN.2 as usize, chest);
    let mut data = ContainerData::empty("minecraft:chest");
    data.slots[0] = crate::item::ItemStack::try_new("minecraft:stone", 5, 64).ok();
    let view = BlockEntitySaveView {
        containers: &std::collections::BTreeMap::from([(SIGN, data)]),
        container_chunks: &std::collections::HashSet::from([(0, 0)]),
        furnaces: &Default::default(),
        furnace_chunks: &Default::default(),
    };
    files
        .save_columns_with_block_entities([&column], &tables, 0, 0, Some(view))
        .expect("save");
    // The record that the chest is gone was compacted away.
    let (mut journal, _) = Journal::open(&files.journal_directory()).expect("journal");
    for edit in sign_records(&tables) {
        journal.append(&edit).expect("append");
    }
    journal.sync().expect("sync");
    drop(journal);

    drop(start_with_signs(&dir));
    let chests = files.load_chunk_containers(0, 0, |_| Some(64));
    assert_eq!(chests.expect("load").len(), 0);
    assert_eq!(
        saved_signs(&dir.join("world")),
        Signs::from([(SIGN, written_sign())])
    );
    drop(guard);
}

#[test]
fn a_sign_in_a_damaged_chunk_stays_in_the_journal() {
    let dir = temp_dir();
    let guard = TempDir(dir.clone());
    let tables = sign_tables();
    let files = WorldFiles::new(&dir.join("world"));
    let column = crate::server::world::column::Column::filled(0, 0, tables.air_state(), 0);
    files.save_columns([&column], &tables, 0, 0).expect("save");
    let region = dir.join("world/dimensions/minecraft/overworld/region/r.0.0.mca");
    let mut bytes = std::fs::read(&region).expect("region");
    // Past the two header sectors, the length and the compression type.
    let start = 2 * 4096 + 5;
    bytes[start..start + 16].fill(0xff);
    std::fs::write(&region, &bytes).expect("damage");
    let records = sign_records(&tables);
    let (mut journal, _) = Journal::open(&files.journal_directory()).expect("journal");
    for edit in &records {
        journal.append(edit).expect("append");
    }
    journal.sync().expect("sync");
    drop(journal);

    // Every start saves the world, which this chunk is left out of.
    for _ in 0..2 {
        let mut server = start_with_signs(&dir);
        server
            .shutdown
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let ended = server.thread.take().expect("running").join();
        ended.expect("no panic").expect("the server ran");
        let (_, edits) = Journal::open(&files.journal_directory()).expect("journal");
        assert_eq!(edits, records);
    }
    assert_eq!(
        std::fs::read(&region).expect("region"),
        bytes,
        "left as it is"
    );
    drop(guard);
}
