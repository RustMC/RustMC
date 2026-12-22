//! Java Edition 26.3 (protocol 777) packet identifiers used by RustMC.
//!
//! Why: the numbers change with every Minecraft version; in one place they can
//! be checked against the official report by one test.
//!
//! Every value comes from the packet report produced by the official 26.3
//! server's data generator (`java -DbundlerMainClass=net.minecraft.data.Main
//! -jar server.jar --reports`), recorded in `docs/PROVENANCE.md`. The report
//! itself is operator-local and is not committed. Only packets RustMC reads or
//! writes are listed; an identifier here is not a claim that the packet's
//! gameplay behavior is implemented.

/// `handshake` phase.
pub mod handshake {
    pub mod serverbound {
        pub const INTENTION: u32 = 0;
    }
}

/// Handshake `intention` next-state values.
pub mod intent {
    pub const STATUS: u32 = 1;
    pub const LOGIN: u32 = 2;
}

/// `status` phase.
pub mod status {
    pub mod serverbound {
        pub const STATUS_REQUEST: u32 = 0;
        pub const PING_REQUEST: u32 = 1;
    }
    pub mod clientbound {
        pub const STATUS_RESPONSE: u32 = 0;
        pub const PONG_RESPONSE: u32 = 1;
    }
}

/// `login` phase.
pub mod login {
    pub mod serverbound {
        pub const HELLO: u32 = 0;
        /// `minecraft:key` (Encryption Response).
        pub const KEY: u32 = 1;
        pub const LOGIN_ACKNOWLEDGED: u32 = 3;
    }
    pub mod clientbound {
        pub const LOGIN_DISCONNECT: u32 = 0;
        /// `minecraft:hello` (Encryption Request).
        pub const HELLO: u32 = 1;
        pub const LOGIN_FINISHED: u32 = 2;
        pub const SET_COMPRESSION: u32 = 3;
    }
}

/// `configuration` phase.
pub mod configuration {
    pub mod serverbound {
        pub const CLIENT_INFORMATION: u32 = 0;
        pub const CUSTOM_PAYLOAD: u32 = 2;
        pub const FINISH_CONFIGURATION: u32 = 3;
        pub const SELECT_KNOWN_PACKS: u32 = 7;
    }
    pub mod clientbound {
        pub const CUSTOM_PAYLOAD: u32 = 1;
        pub const DISCONNECT: u32 = 2;
        pub const FINISH_CONFIGURATION: u32 = 3;
        pub const REGISTRY_DATA: u32 = 7;
        pub const UPDATE_ENABLED_FEATURES: u32 = 13;
        pub const UPDATE_TAGS: u32 = 14;
        pub const SELECT_KNOWN_PACKS: u32 = 15;
    }
}

/// `play` phase.
pub mod play {
    pub mod serverbound {
        pub const ACCEPT_TELEPORTATION: u32 = 0;
        pub const ATTACK: u32 = 1;
        pub const CHAT_ACK: u32 = 6;
        pub const CHAT_COMMAND: u32 = 7;
        pub const CHAT_COMMAND_SIGNED: u32 = 8;
        pub const CHAT: u32 = 9;
        pub const CHAT_SESSION_UPDATE: u32 = 10;
        pub const CHUNK_BATCH_RECEIVED: u32 = 11;
        pub const CLIENT_COMMAND: u32 = 12;
        pub const CLIENT_TICK_END: u32 = 13;
        pub const CLIENT_INFORMATION: u32 = 14;
        pub const CONTAINER_CLICK: u32 = 18;
        pub const CONTAINER_CLOSE: u32 = 19;
        pub const CUSTOM_PAYLOAD: u32 = 22;
        pub const INTERACT: u32 = 26;
        pub const KEEP_ALIVE: u32 = 28;
        pub const MOVE_PLAYER_POS: u32 = 30;
        pub const MOVE_PLAYER_POS_ROT: u32 = 31;
        pub const MOVE_PLAYER_ROT: u32 = 32;
        pub const MOVE_PLAYER_STATUS_ONLY: u32 = 33;
        pub const PICK_ITEM_FROM_BLOCK: u32 = 36;
        pub const PICK_ITEM_FROM_ENTITY: u32 = 37;
        pub const PLACE_RECIPE: u32 = 39;
        pub const PLAYER_ABILITIES: u32 = 40;
        pub const PLAYER_ACTION: u32 = 41;
        pub const PLAYER_COMMAND: u32 = 42;
        pub const PLAYER_INPUT: u32 = 43;
        pub const PLAYER_LOADED: u32 = 44;
        pub const PUNCH: u32 = 46;
        pub const RECIPE_BOOK_CHANGE_SETTINGS: u32 = 47;
        pub const RECIPE_BOOK_SEEN_RECIPE: u32 = 48;
        pub const SET_CARRIED_ITEM: u32 = 54;
        pub const SET_CREATIVE_MODE_SLOT: u32 = 57;
        pub const SIGN_UPDATE: u32 = 62;
        pub const SPECTATOR_ACTION: u32 = 63;
        pub const USE_ITEM_ON: u32 = 66;
        pub const USE_ITEM: u32 = 67;
    }
    pub mod clientbound {
        pub const ADD_ENTITY: u32 = 1;
        pub const BLOCK_CHANGED_ACK: u32 = 4;
        pub const BLOCK_DESTRUCTION: u32 = 5;
        pub const BLOCK_ENTITY_DATA: u32 = 6;
        pub const BLOCK_EVENT: u32 = 7;
        pub const BLOCK_UPDATE: u32 = 8;
        pub const CHANGE_DIFFICULTY: u32 = 10;
        pub const CHUNK_BATCH_FINISHED: u32 = 11;
        pub const CHUNK_BATCH_START: u32 = 12;
        pub const COMMANDS: u32 = 16;
        pub const CONTAINER_CLOSE: u32 = 17;
        pub const CONTAINER_SET_CONTENT: u32 = 18;
        pub const CONTAINER_SET_DATA: u32 = 19;
        pub const CONTAINER_SET_SLOT: u32 = 20;
        pub const DAMAGE_EVENT: u32 = 25;
        pub const DISCONNECT: u32 = 32;
        pub const DISGUISED_CHAT: u32 = 33;
        pub const ENTITY_EVENT: u32 = 34;
        pub const ENTITY_POSITION_SYNC: u32 = 35;
        pub const EXPLODE: u32 = 36;
        pub const FORGET_LEVEL_CHUNK: u32 = 38;
        pub const GAME_EVENT: u32 = 39;
        pub const HURT_ANIMATION: u32 = 43;
        pub const KEEP_ALIVE: u32 = 45;
        pub const LEVEL_CHUNK_WITH_LIGHT: u32 = 46;
        pub const LEVEL_EVENT: u32 = 47;
        pub const LOGIN: u32 = 50;
        pub const OPEN_SCREEN: u32 = 60;
        pub const OPEN_SIGN_EDITOR: u32 = 61;
        pub const PLACE_GHOST_RECIPE: u32 = 64;
        pub const PLAYER_ABILITIES: u32 = 65;
        pub const PLAYER_CHAT: u32 = 66;
        pub const PLAYER_COMBAT_KILL: u32 = 69;
        pub const PLAYER_INFO_REMOVE: u32 = 70;
        pub const PLAYER_INFO_UPDATE: u32 = 71;
        pub const PLAYER_LOOK_AT: u32 = 72;
        pub const PLAYER_POSITION: u32 = 73;
        pub const RECIPE_BOOK_ADD: u32 = 75;
        pub const RECIPE_BOOK_SETTINGS: u32 = 77;
        pub const REMOVE_ENTITIES: u32 = 78;
        pub const RESPAWN: u32 = 84;
        pub const ROTATE_HEAD: u32 = 85;
        pub const SET_CHUNK_CACHE_CENTER: u32 = 96;
        pub const SET_DEFAULT_SPAWN_POSITION: u32 = 99;
        pub const SET_ENTITY_DATA: u32 = 101;
        pub const SET_ENTITY_MOTION: u32 = 103;
        pub const SET_EQUIPMENT: u32 = 104;
        pub const SET_EXPERIENCE: u32 = 105;
        pub const SET_HEALTH: u32 = 106;
        pub const SET_HELD_SLOT: u32 = 107;
        pub const SET_TIME: u32 = 115;
        pub const SOUND: u32 = 119;
        pub const SWING_ANIMATION: u32 = 123;
        pub const SYSTEM_CHAT: u32 = 124;
        pub const TAKE_ITEM_ENTITY: u32 = 127;
        pub const UPDATE_ATTRIBUTES: u32 = 134;
        pub const UPDATE_RECIPES: u32 = 136;
    }
}

#[cfg(test)]
mod tests;
