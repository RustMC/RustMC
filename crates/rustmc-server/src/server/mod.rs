//! The playable multiplayer server: shared world, game loop and the
//! connections that feed it.
//!
//! Why: this is the server players share.
//! Done: see submodules. Not done: see `docs/STAGE.md`.

pub mod access;
pub mod config;
pub mod connection;
pub mod console;
pub mod game;
pub mod items;
pub mod join;
pub mod launch;
pub mod listener;
pub mod log;
pub mod ops;
pub mod placement;
pub mod profiles;
pub mod world;

use std::fmt;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc::sync_channel;
use std::thread;

use config::ServerConfig;
#[cfg(test)]
use config::TerrainKind;
use game::Game;
use world::store::ChunkStore;
#[cfg(test)]
use world::terrain::TerrainPalette;
use world::workers::{ChunkWorkers, ColumnSource};

use crate::chunk_adapter::RegistryTables;
use crate::protocol::ids::ProtocolIds;
use crate::storage::container_journal::ContainerJournal;
use crate::storage::journal::Journal;
use crate::storage::world_files::{LevelData, StorageError, WorldFiles};
#[cfg(test)]
use crate::world::Generator;

use crate::net::crypto::ServerKey;
use crate::net::login::LoginContext;
use crate::net::session_server::{HttpSessionServer, SessionVerifier};

/// Events each player may have queued for the game loop before its reader
/// waits; the waiting is TCP backpressure on that client alone.
pub const EVENTS_PER_PLAYER: usize = 64;

/// Why the server could not start or stopped with an error.
#[derive(Debug)]
pub enum ServerError {
    /// The vanilla generator could not load its data.
    Worldgen(String),
    Manifest(String),
    /// The registry table is missing, invalid or lacks a default-terrain name.
    Registry(String),
    /// The world directory could not be read or written.
    Storage(StorageError),
    /// No block tags were found below this directory. Fluids, falling blocks
    /// and light follow them, so the server does not start without.
    BlockTags(std::path::PathBuf),
    /// The operator list could not be read.
    Ops(String),
    /// The encryption key for online mode could not be made.
    Key(crate::net::crypto::CryptoError),
    /// The game port could not be opened, usually because another program
    /// (often another server) already uses it.
    Listen(SocketAddr, std::io::Error),
    Bind(std::io::Error),
    Accept(std::io::Error),
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ops(error) => write!(f, "operator list: {error}"),
            Self::BlockTags(root) => write!(
                f,
                "no block tags in {}/data/minecraft/tags/block: the official data is incomplete",
                root.display()
            ),
            Self::Manifest(error) => write!(f, "registry manifest: {error}"),
            Self::Registry(error) => write!(f, "registry table: {error}"),
            Self::Storage(error) => write!(f, "world storage: {error}"),
            Self::Worldgen(error) => write!(f, "world generation data: {error}"),
            Self::Key(error) => write!(f, "server key: {error}"),
            Self::Listen(address, error) => write!(f, "cannot listen on {address}: {error}"),
            Self::Bind(error) => write!(f, "cannot start a server thread: {error}"),
            Self::Accept(error) => write!(f, "accept failed: {error}"),
        }
    }
}

impl std::error::Error for ServerError {}

/// Runs the server until `shutdown` is set. `on_bound` receives the
/// listening address once the socket is open.
pub fn run(
    config: ServerConfig,
    shutdown: Arc<AtomicBool>,
    verifier: Option<Arc<dyn SessionVerifier>>,
    on_bound: impl FnOnce(SocketAddr),
) -> Result<(), ServerError> {
    let manifest = Arc::new(
        crate::registry_manifest::load(&config.registry_manifest).map_err(ServerError::Manifest)?,
    );
    let table = std::fs::read_to_string(&config.registry_table)
        .map_err(|error| ServerError::Registry(error.to_string()))?;
    let tables = Arc::new(
        RegistryTables::from_provisioned(&table)
            .map_err(|error| ServerError::Registry(error.to_string()))?,
    );
    #[cfg(test)]
    let palette = TerrainPalette::resolve(&tables)
        .map_err(|error| ServerError::Registry(error.to_string()))?;
    let files = WorldFiles::new(&config.world_dir);
    // A saved world keeps its own seed; the configured one starts new worlds.
    let level = files
        .load_level()
        .map_err(ServerError::Storage)?
        .unwrap_or(LevelData {
            seed: config.seed,
            world_age: 0,
            day_time: 0,
        });
    // Written before anyone joins, so player files never outlive the seed
    // their positions were saved in.
    files.save_level(&level).map_err(ServerError::Storage)?;
    let (journal, replay) = Journal::open(&files.journal_path())
        .map_err(|error| ServerError::Storage(StorageError::Io(files.journal_path(), error)))?;
    let (container_journal, container_replay) =
        ContainerJournal::open(&files.container_journal_path()).map_err(|error| {
            ServerError::Storage(StorageError::Io(files.container_journal_path(), error))
        })?;
    let source = Arc::new(ColumnSource {
        files,
        // The simple generator hashes the signed seed's bits.
        #[cfg(test)]
        generator: Generator::new(level.seed as u64),
        #[cfg(test)]
        palette,
        tables: Arc::clone(&tables),
    });
    let ids = Arc::new(
        ProtocolIds::load_file(&config.registries_report)
            .map_err(|error| ServerError::Registry(error.to_string()))?,
    );
    if ids.entity_type_id(game::PLAYER_ENTITY_TYPE).is_none() {
        return Err(ServerError::Registry(format!(
            "{} has no {} entity type",
            config.registries_report.display(),
            game::PLAYER_ENTITY_TYPE
        )));
    }
    let items = items::ItemTable::load(&config.item_components)
        .map_err(|error| ServerError::Registry(error.to_string()))?;
    let loot = if config
        .loot_data
        .join("minecraft")
        .join("loot_table")
        .is_dir()
    {
        Some(
            crate::loot::LootTables::load(&config.loot_data)
                .map_err(|error| ServerError::Registry(error.to_string()))?,
        )
    } else {
        log::event(
            "loot_tables_missing",
            &[
                ("path", &config.loot_data.display()),
                ("effect", &"blocks drop nothing"),
            ],
        );
        None
    };
    let recipes = if config.loot_data.join("minecraft").join("recipe").is_dir() {
        Some(
            crate::recipes::Recipes::load(&config.loot_data)
                .map_err(|error| ServerError::Registry(error.to_string()))?,
        )
    } else {
        log::event(
            "recipes_missing",
            &[
                ("path", &config.loot_data.display()),
                ("effect", &"crafting disabled"),
            ],
        );
        None
    };
    let mut recipes = recipes;
    if let Some(recipes) = recipes.as_mut() {
        if config
            .loot_data
            .join("minecraft")
            .join("context_int_provider")
            .is_dir()
        {
            recipes.fuels = crate::recipes::fuels::FuelTable::load(&config.loot_data, &items)
                .map_err(|error| ServerError::Registry(error.to_string()))?;
        } else {
            log::event(
                "fuels_missing",
                &[
                    ("path", &config.loot_data.display()),
                    ("effect", &"nothing burns in furnaces"),
                ],
            );
        }
    }
    let ops =
        ops::Ops::load(&config.ops_file).map_err(|error| ServerError::Ops(error.to_string()))?;
    let access = access::SharedAccess::new(access::AccessControl::load(
        &config.whitelist_file,
        &config.banned_players_file,
        config.whitelist,
        config.enforce_whitelist,
        ops.uuids(),
    ));
    let tags_root = config.loot_data.parent().unwrap_or(&config.worldgen_data);
    let block_tags = match crate::vanilla::feature::BlockTags::load(tags_root) {
        Ok(tags) if !tags.is_empty() => tags,
        _ => crate::vanilla::feature::BlockTags::load(&config.worldgen_data).unwrap_or_default(),
    };
    #[cfg(test)]
    let block_tags = if block_tags.is_empty() {
        crate::vanilla::feature::BlockTags::for_tests()
    } else {
        block_tags
    };
    if block_tags.is_empty() {
        return Err(ServerError::BlockTags(config.worldgen_data.clone()));
    }
    let key = Arc::new(ServerKey::generate().map_err(ServerError::Key)?);
    let verifier = verifier.unwrap_or_else(|| {
        Arc::new(HttpSessionServer::new(
            &config.session_server,
            &config.profile_server,
        ))
    });
    let online = Arc::new(AtomicUsize::new(0));
    let config = Arc::new(config);
    let context = Arc::new(LoginContext {
        online_mode: config.online_mode,
        compression_threshold: config.compression_threshold,
        motd: config.motd.clone(),
        max_players: config.max_players,
        online_players: Arc::clone(&online),
        manifest: Arc::clone(&manifest),
        key,
        verifier: Arc::clone(&verifier),
        access: Arc::new(access.clone()),
    });
    let (events, queue) = sync_channel(config.max_players * EVENTS_PER_PLAYER);
    let results = events.clone();
    let profiles =
        profiles::Profiles::spawn(verifier, events.clone()).map_err(ServerError::Bind)?;
    // Loaded before the port opens: nobody can connect to a server that then
    // fails to start, and an error leaves no thread behind that listens.
    #[cfg(test)]
    let workers = match config.terrain {
        TerrainKind::Simple => {
            ChunkWorkers::spawn(config.generation_workers, Arc::clone(&source), results)
                .map_err(ServerError::Bind)?
        }
        TerrainKind::Vanilla => spawn_vanilla_workers(&config, level.seed, &source, results)?,
    };
    #[cfg(not(test))]
    let workers = spawn_vanilla_workers(&config, level.seed, &source, results)?;
    let listener = TcpListener::bind(config.address)
        .map_err(|error| ServerError::Listen(config.address, error))?;
    let address = listener
        .local_addr()
        .map_err(|error| ServerError::Listen(config.address, error))?;
    log::event(
        "server_started",
        &[
            ("address", &address),
            ("online_mode", &config.online_mode),
            ("max_players", &config.max_players),
        ],
    );
    on_bound(address);
    if config.console {
        console::spawn(events.clone()).map_err(ServerError::Bind)?;
    }
    let accept = {
        let config = Arc::clone(&config);
        let shutdown = Arc::clone(&shutdown);
        thread::Builder::new()
            .name("accept".to_owned())
            .spawn(move || listener::accept_loop(listener, config, context, events, shutdown))
            .map_err(ServerError::Bind)?
    };
    let store = ChunkStore::new(workers, tables);
    let mut game = Game::new(
        Arc::clone(&config),
        manifest,
        online,
        game::World {
            source,
            store,
            journal,
            container_journal,
            level,
        },
        game::Rules {
            ops,
            access,
            profiles,
            items,
            loot,
            block_tags,
            recipes,
        },
        ids,
    );
    game.recover(&replay, &container_replay, &queue)
        .map_err(ServerError::Storage)?;
    game.run(&queue, &shutdown);
    let result = accept
        .join()
        .unwrap_or_else(|_| Err(std::io::Error::other("accept thread panicked")));
    log::event("server_stopped", &[]);
    result.map_err(ServerError::Accept)
}

/// Starts the vanilla chunk engine on the operator's official data.
fn spawn_vanilla_workers(
    config: &ServerConfig,
    seed: i64,
    source: &Arc<ColumnSource>,
    results: std::sync::mpsc::SyncSender<connection::Event>,
) -> Result<ChunkWorkers, ServerError> {
    ChunkWorkers::spawn_vanilla(
        config.generation_workers,
        &config.worldgen_data,
        seed,
        Arc::clone(source),
        results,
    )
    .map_err(ServerError::Worldgen)
}

#[cfg(test)]
mod tests;
