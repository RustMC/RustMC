//! End-to-end loopback tests for hostile monsters (zombie, skeleton + bow/arrows,
//! spider, creeper + fuse/EXPLODE), `/difficulty peaceful` despawning, and PvP melee.
//!
//! Why: fighting needs a monster, a player and their clients together.

use super::*;
use crate::net::identity::uuid_text;
use crate::storage::journal::{BlockEdit, Edit, Journal};

const ARROW_TYPE: u32 = 6;
const CREEPER_TYPE: u32 = 32;
const PLAYER_TYPE: u32 = 159;
const XP_ORB_TYPE: u32 = 50;
const SKELETON_TYPE: u32 = 118;
const SPIDER_TYPE: u32 = 127;
const ZOMBIE_TYPE: u32 = 154;

const MONSTER_REGISTRIES: &str = r#"{
    "minecraft:item": { "entries": {
        "minecraft:air": { "protocol_id": 0 },
        "minecraft:bow": { "protocol_id": 1008 },
        "minecraft:diamond_sword": { "protocol_id": 1050 },
        "minecraft:rotten_flesh": { "protocol_id": 1185 },
        "minecraft:bone": { "protocol_id": 1186 },
        "minecraft:arrow": { "protocol_id": 1187 },
        "minecraft:string": { "protocol_id": 1188 },
        "minecraft:spider_eye": { "protocol_id": 1189 },
        "minecraft:gunpowder": { "protocol_id": 1190 }
    } },
    "minecraft:data_component_type": { "entries": {
        "minecraft:max_stack_size": { "protocol_id": 1 }
    } },
    "minecraft:potion": { "entries": { "minecraft:water": { "protocol_id": 0 } } },
    "minecraft:mob_effect": { "entries": { "minecraft:speed": { "protocol_id": 0 } } },
    "minecraft:entity_type": { "entries": {
        "minecraft:arrow": { "protocol_id": 6 },
        "minecraft:creeper": { "protocol_id": 32 },
        "minecraft:experience_orb": { "protocol_id": 50 },
        "minecraft:item": { "protocol_id": 72 },
        "minecraft:skeleton": { "protocol_id": 118 },
        "minecraft:spider": { "protocol_id": 127 },
        "minecraft:zombie": { "protocol_id": 154 },
        "minecraft:player": { "protocol_id": 159 }
    } },
    "minecraft:particle_type": { "entries": {
        "minecraft:explosion_emitter": { "protocol_id": 29 },
        "minecraft:poof": { "protocol_id": 69 },
        "minecraft:smoke": { "protocol_id": 72 }
    } },
    "minecraft:attribute": { "entries": { "minecraft:movement_speed": { "protocol_id": 26 } } },
    "minecraft:sound_event": { "entries": {
        "minecraft:entity.arrow.hit": { "protocol_id": 85 },
        "minecraft:entity.arrow.hit_player": { "protocol_id": 86 },
        "minecraft:entity.creeper.death": { "protocol_id": 479 },
        "minecraft:entity.creeper.hurt": { "protocol_id": 480 },
        "minecraft:entity.creeper.primed": { "protocol_id": 481 },
        "minecraft:entity.experience_orb.pickup": { "protocol_id": 622 },
        "minecraft:entity.generic.explode": { "protocol_id": 703 },
        "minecraft:entity.skeleton.ambient": { "protocol_id": 1483 },
        "minecraft:entity.skeleton.death": { "protocol_id": 1485 },
        "minecraft:entity.skeleton.hurt": { "protocol_id": 1494 },
        "minecraft:entity.skeleton.shoot": { "protocol_id": 1495 },
        "minecraft:entity.spider.ambient": { "protocol_id": 1582 },
        "minecraft:entity.spider.death": { "protocol_id": 1583 },
        "minecraft:entity.spider.hurt": { "protocol_id": 1584 },
        "minecraft:entity.zombie.ambient": { "protocol_id": 1873 },
        "minecraft:entity.zombie.death": { "protocol_id": 1878 },
        "minecraft:entity.zombie.hurt": { "protocol_id": 1885 }
    } }
}"#;

fn start_monster_server(dir: &std::path::Path, base_y: i32) -> TestServer {
    let manifest = dir.join("registries.toml");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let table = dir.join("registry-table.json");
    std::fs::write(&table, registry_table()).expect("table");
    let report = dir.join("registries.json");
    std::fs::write(&report, MONSTER_REGISTRIES).expect("report");
    let items = dir.join("minecraft/components/item");
    std::fs::create_dir_all(&items).expect("items");
    for (item, max) in [
        ("bow", 1),
        ("diamond_sword", 1),
        ("rotten_flesh", 64),
        ("bone", 64),
        ("arrow", 64),
        ("string", 64),
        ("spider_eye", 64),
        ("gunpowder", 64),
    ] {
        std::fs::write(
            items.join(format!("{item}.json")),
            format!(r#"{{"components":{{"minecraft:max_stack_size":{max}}}}}"#),
        )
        .expect("item");
    }
    let op_uuid = offline_uuid("Hunter");
    std::fs::write(
        dir.join("ops.json"),
        serde_json::json!([{
            "uuid": uuid_text(&op_uuid),
            "name": "Hunter",
            "level": 4,
            "bypassesPlayerLimit": false
        }])
        .to_string(),
    )
    .expect("ops");

    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).expect("world");
    let air = crate::server::world::flat::Block::Air as u32;
    let stone = crate::server::world::flat::Block::Stone as u32;
    {
        let (mut journal, _) = Journal::open(
            &crate::storage::world_files::WorldFiles::new(&world_dir).journal_directory(),
        )
        .expect("journal");
        for x in -12..=12 {
            for z in -12..=12 {
                for y in base_y..=(base_y + 4) {
                    journal
                        .append(&Edit::Block(BlockEdit {
                            x,
                            y,
                            z,
                            state: air,
                        }))
                        .expect("air");
                }
                journal
                    .append(&Edit::Block(BlockEdit {
                        x,
                        y: base_y - 1,
                        z,
                        state: stone,
                    }))
                    .expect("floor");
            }
        }
        journal.sync().expect("sync");
    }

    let mut config = ServerConfig::with_registries(manifest, table, report);
    config.ops_file = dir.join("ops.json");
    config.world_dir = world_dir;
    config.game_mode = crate::server::join::GameMode::Survival;
    config.generation_workers = 2;
    config.address = "127.0.0.1:0".parse().expect("address");
    config.online_mode = false;
    config.max_players = 4;
    config.motd = "monster-test".to_owned();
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
    TestServer {
        address,
        shutdown,
        thread: Some(thread),
        dir: None,
    }
}

fn send_command(client: &mut Client, cmd: &str) {
    let mut body = Vec::new();
    put_string(cmd, &mut body);
    client.send(play::serverbound::CHAT_COMMAND, &body);
}

/// What a failed assertion tells: the player's health and the entities that
/// came, in order, in the part before and in this one.
fn seen(before: &[Packet], now: &[Packet]) -> String {
    let short = |packets: &[Packet]| -> Vec<String> {
        packets
            .iter()
            .filter_map(|p| match p.id {
                play::clientbound::SET_HEALTH => {
                    let health = f32::from_be_bytes(p.body[..4].try_into().ok()?);
                    Some(format!("health {health:.1}"))
                }
                play::clientbound::ADD_ENTITY => {
                    let (id, kind) = parse_add_entity(&p.body);
                    Some(format!("entity {id} of type {kind}"))
                }
                play::clientbound::REMOVE_ENTITIES => Some(format!("removed {:?}", p.body)),
                play::clientbound::SET_ENTITY_DATA => Some(format!("data {:?}", p.body)),
                play::clientbound::SYSTEM_CHAT => {
                    Some(String::from_utf8_lossy(&p.body).into_owned())
                }
                _ => None,
            })
            .collect()
    };
    format!("before: {:?}, now: {:?}", short(before), short(now))
}

fn send_attack(client: &mut Client, entity_id: i32) {
    let mut body = Vec::new();
    put_varint(entity_id as u32, &mut body);
    client.send(play::serverbound::ATTACK, &body);
}

fn parse_add_entity(body: &[u8]) -> (i32, u32) {
    let (eid, n1) = read_varint(body).expect("eid").expect("eid");
    let (etype, _) = read_varint(&body[n1 + 16..]).expect("type").expect("type");
    (eid as i32, etype)
}

#[test]
fn zombie_skeleton_creeper_peaceful_and_pvp_combat_work_end_to_end() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let base_y = crate::server::world::flat::SURFACE_Y;
    let server = start_monster_server(&dir, base_y);
    let mut hunter = join_playing(server.address, "Hunter");
    receive_until(&mut hunter, play::clientbound::CHUNK_BATCH_FINISHED);
    let _ = collect_for(&mut hunter, Duration::from_millis(150));

    // Set night time so zombie/skeleton don't burn and spider is active.
    send_command(&mut hunter, "time set midnight");
    send_command(&mut hunter, "give @s diamond_sword 1");
    let _ = collect_for(&mut hunter, Duration::from_millis(150));

    // 1. Summon Zombie right next to Hunter -> zombie attacks Hunter (`SET_HEALTH` < 20),
    //    then Hunter kills Zombie with 3 diamond-sword hits -> XP orbs + death!
    send_command(&mut hunter, &format!("summon zombie 1.8 {base_y} 0.5"));
    let is_hurt = |p: &Packet| {
        p.id == play::clientbound::SET_HEALTH
            && f32::from_be_bytes(p.body[..4].try_into().expect("hp")) < 20.0
    };
    let pkts = collect_until(&mut hunter, Duration::from_millis(900), |seen| {
        !added_entities(seen, ZOMBIE_TYPE).is_empty() && seen.iter().any(is_hurt)
    });
    let zombie_eid = pkts
        .iter()
        .find_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(_, et)| *et == ZOMBIE_TYPE)
                .map(|(eid, _)| eid)
        })
        .expect("zombie spawned");
    let hurt_by_zombie = pkts.iter().any(is_hurt);
    assert!(hurt_by_zombie, "zombie must hit nearby Survival player");

    // Hit until the zombie dies: a hit inside its hurt immunity (10 ticks) is
    // ignored, and a slow runner can still be inside it after 600 ms.
    let mut got_zombie_xp = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !got_zombie_xp && std::time::Instant::now() < deadline {
        send_attack(&mut hunter, zombie_eid);
        let pkts = collect_for(&mut hunter, Duration::from_millis(600));
        if pkts.iter().any(|p| {
            p.id == play::clientbound::SET_EXPERIENCE
                || (p.id == play::clientbound::ADD_ENTITY
                    && parse_add_entity(&p.body).1 == XP_ORB_TYPE)
        }) {
            got_zombie_xp = true;
        }
    }
    assert!(got_zombie_xp, "killing zombie must drop/award XP");

    // 2. Summon Skeleton 7 blocks away -> spawns with bow `SET_EQUIPMENT` & shoots an Arrow!
    send_command(&mut hunter, &format!("summon skeleton 7.5 {base_y} 0.5"));
    // Only until the first arrow: more of them would kill the player.
    let pkts = collect_until(&mut hunter, Duration::from_millis(100), |seen| {
        !added_entities(seen, ARROW_TYPE).is_empty()
    });
    let skel_eid = pkts
        .iter()
        .find_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(_, et)| *et == SKELETON_TYPE)
                .map(|(eid, _)| eid)
        })
        .expect("skeleton spawned");
    assert!(
        pkts.iter()
            .any(|p| p.id == play::clientbound::SET_EQUIPMENT),
        "skeleton must send SET_EQUIPMENT with bow"
    );
    assert!(
        pkts.iter()
            .any(|p| p.id == play::clientbound::ADD_ENTITY
                && parse_add_entity(&p.body).1 == ARROW_TYPE),
        "skeleton must shoot minecraft:arrow projectile"
    );
    // The bow goes up before the arrow flies.
    let is_drawn = |p: &Packet| {
        if p.id != play::clientbound::SET_ENTITY_DATA {
            return false;
        }
        let (entity, n) = read_varint(&p.body).unwrap().unwrap();
        entity as i32 == skel_eid && p.body[n..].starts_with(&[8, 0, 1])
    };
    let drawn = pkts.iter().position(is_drawn).expect("bow drawn");
    let shot = pkts
        .iter()
        .position(|p| {
            p.id == play::clientbound::ADD_ENTITY && parse_add_entity(&p.body).1 == ARROW_TYPE
        })
        .expect("arrow");
    assert!(drawn < shot);
    let before = pkts;

    // 3. Summon Creeper 1.8 blocks away -> swells (`10 01 01`), primes, explodes with 82-byte `EXPLODE` (36)!
    // The skeleton goes first: its arrows could kill the player, and creepers
    // leave the dead alone.
    send_command(&mut hunter, "difficulty peaceful");
    send_command(&mut hunter, "difficulty normal");
    send_command(&mut hunter, &format!("summon creeper 2.0 {base_y} 0.5"));
    // The fuse is 30 ticks; a slow runner takes longer, so read until the
    // explosion arrives, within 10 s.
    let mut pkts = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !pkts
        .iter()
        .any(|p: &Packet| p.id == play::clientbound::EXPLODE)
        && std::time::Instant::now() < deadline
    {
        pkts.extend(collect_for(&mut hunter, Duration::from_millis(500)));
    }
    let creeper_eid = pkts
        .iter()
        .find_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(_, et)| *et == CREEPER_TYPE)
                .map(|(eid, _)| eid)
        })
        .expect("creeper spawned");
    let _ = creeper_eid;
    let seen = seen(&before, &pkts);
    let explode = pkts
        .iter()
        .find(|p| p.id == play::clientbound::EXPLODE)
        .unwrap_or_else(|| panic!("creeper must detonate and send EXPLODE (36); {seen}"));
    assert_eq!(
        explode.body.len(),
        82,
        "EXPLODE with player knockback must be exact 82-byte Official 26.3 layout"
    );
    assert!(
        pkts.iter().any(|p| p.id == play::clientbound::BLOCK_UPDATE),
        "creeper explosion must break floor blocks"
    );

    // 4. Summon Spider, then `/difficulty peaceful` -> `CHANGE_DIFFICULTY` (0, 0) & spider removed!
    send_command(&mut hunter, &format!("summon spider 4.0 {base_y} 0.5"));
    // Read until the spider appears: a busy runner can take longer than one
    // short window to run the command.
    let is_spider = |p: &Packet| {
        p.id == play::clientbound::ADD_ENTITY && parse_add_entity(&p.body).1 == SPIDER_TYPE
    };
    let mut pkts = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !pkts.iter().any(is_spider) && std::time::Instant::now() < deadline {
        pkts.extend(collect_for(&mut hunter, Duration::from_millis(250)));
    }
    assert!(pkts.iter().any(is_spider), "spider spawned");
    send_command(&mut hunter, "difficulty peaceful");
    let pkts = collect_until(&mut hunter, Duration::from_millis(300), |seen| {
        [
            play::clientbound::CHANGE_DIFFICULTY,
            play::clientbound::REMOVE_ENTITIES,
        ]
        .iter()
        .all(|&id| seen.iter().any(|p| p.id == id))
    });
    assert!(
        pkts.iter()
            .any(|p| p.id == play::clientbound::CHANGE_DIFFICULTY && p.body == vec![0, 0]),
        "difficulty peaceful must send CHANGE_DIFFICULTY(0, 0)"
    );
    assert!(
        pkts.iter()
            .any(|p| p.id == play::clientbound::REMOVE_ENTITIES),
        "Peaceful difficulty must despawn hostiles"
    );

    // Respawn Hunter if the creeper blast killed them, before PvP test.
    hunter.send(play::serverbound::CLIENT_COMMAND, &[0]);
    let _ = collect_for(&mut hunter, Duration::from_millis(350));

    // 5. PvP melee: second player joins right at spawn, Hunter attacks them -> Rival loses health!
    let mut rival = join_playing(server.address, "Rival");
    receive_until(&mut rival, play::clientbound::CHUNK_BATCH_FINISHED);
    let pkts = collect_until(&mut hunter, Duration::from_millis(250), |seen| {
        !added_entities(seen, PLAYER_TYPE).is_empty()
    });
    let rival_eid = pkts
        .iter()
        .find_map(|p| {
            (p.id == play::clientbound::ADD_ENTITY)
                .then(|| parse_add_entity(&p.body))
                .filter(|(_, et)| *et == PLAYER_TYPE)
                .map(|(eid, _)| eid)
        })
        .expect("hunter sees rival player entity");
    send_attack(&mut hunter, rival_eid);
    let rival_pkts = collect_until(&mut rival, Duration::from_millis(300), |seen| {
        seen.iter().any(is_hurt)
    });
    let rival_hurt = rival_pkts.iter().any(is_hurt);
    assert!(rival_hurt, "PvP melee attack must damage rival player");

    drop(rival);
    drop(hunter);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_explosion_hurts_a_monster_before_blocks_break() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let base_y = crate::server::world::flat::SURFACE_Y;
    let server = start_monster_server(&dir, base_y);
    let mut hunter = join_playing(server.address, "Hunter");
    receive_until(&mut hunter, play::clientbound::CHUNK_BATCH_FINISHED);
    send_command(&mut hunter, "time set midnight");
    send_command(&mut hunter, &format!("summon creeper 2.0 {base_y} 0.5"));
    send_command(&mut hunter, &format!("summon spider 4.5 {base_y} 0.5"));
    let is_explosion = |p: &Packet| p.id == play::clientbound::EXPLODE;
    let pkts = collect_until(&mut hunter, Duration::from_secs(10), |seen| {
        seen.iter().any(is_explosion)
    });
    let spider = added_entities(&pkts, SPIDER_TYPE)[0];
    let hurt = pkts.iter().position(|p| {
        p.id == play::clientbound::DAMAGE_EVENT
            && read_varint(&p.body).expect("id").expect("id").0 == spider as u32
    });
    let explosion = pkts.iter().position(is_explosion).expect("an explosion");
    assert!(
        hurt.is_some_and(|hurt| hurt < explosion),
        "bodies are hurt before the blocks go"
    );
    drop((hunter, server));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_zombie_that_falls_from_eight_blocks_loses_five_health() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("dir");
    let base_y = crate::server::world::flat::SURFACE_Y;
    let server = start_monster_server(&dir, base_y);
    let mut hunter = join_playing(server.address, "Hunter");
    receive_until(&mut hunter, play::clientbound::CHUNK_BATCH_FINISHED);
    send_command(&mut hunter, "time set midnight");
    send_command(
        &mut hunter,
        &format!("summon zombie 10.5 {} 0.5", base_y + 8),
    );

    let zombie = |seen: &[Packet]| added_entities(seen, ZOMBIE_TYPE).first().copied();
    let of_zombie = |seen: &[Packet], id| -> Option<Vec<u8>> {
        let eid = zombie(seen)?;
        seen.iter()
            .filter(|packet| packet.id == id)
            .find_map(|packet| {
                let (other, length) = read_varint(&packet.body).ok()??;
                (other as i32 == eid).then(|| packet.body[length..].to_vec())
            })
    };
    // 5 of 20 health is gone, in the entry for health. It arrives after the hit.
    let mut left = vec![9, 3];
    left.extend(15.0f32.to_be_bytes());
    let is_left = |packet: &Packet| {
        packet.id == play::clientbound::SET_ENTITY_DATA
            && packet.body.windows(left.len()).any(|bytes| bytes == left)
    };
    let mut seen = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !seen.iter().any(is_left) && std::time::Instant::now() < deadline {
        seen.extend(collect_for(&mut hunter, Duration::from_millis(200)));
    }
    assert!(seen.iter().any(is_left), "15 health left");
    let damage = of_zombie(&seen, play::clientbound::DAMAGE_EVENT).expect("the fall hurts");
    // No attacker and no place it came from.
    assert_eq!(damage[damage.len() - 3..], [0, 0, 0]);
}
