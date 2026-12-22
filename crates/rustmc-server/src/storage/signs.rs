//! Signs in the official 26.3 chunk NBT format.
//!
//! Why: the text of a sign does not fit in its block state, so it stands in
//! the chunk's `block_entities`, where the official server finds it too.
//! Done: `minecraft:sign` and `minecraft:hanging_sign` with the text, color
//! and glow of both sides and the wax; formatted text and tags RustMC does not
//! use are written back unchanged; the form clients get.
//! TODO: commands and links in the text of a sign, which the official server
//! runs when the sign is used; only commands and map tools can make them.
//!
//! Sources: chunk files, `/data get` and packets of the official 26.3 server
//! (docs/provenance/blocks.md).

use std::collections::BTreeMap;

use super::nbt::{Tag, compound};

/// Lines on one side of a sign.
pub const LINES: usize = 4;

/// The colors text can be dyed in.
const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const DEFAULT_COLOR: &str = "black";
/// The text of a side as someone with a chat filter sees it.
const FILTERED: &str = "filtered_messages";

/// The color a dye gives, if `item` is one.
pub fn dye_color(item: &str) -> Option<&'static str> {
    let name = item.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    COLORS.into_iter().find(|color| *color == name)
}

/// The two block entity types of signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignKind {
    Sign,
    HangingSign,
}

impl SignKind {
    /// The kind of sign the block named `base` is, if it is one.
    pub fn of_block(base: &str) -> Option<Self> {
        if base.ends_with("_hanging_sign") {
            Some(Self::HangingSign)
        } else if base.ends_with("_sign") {
            Some(Self::Sign)
        } else {
            None
        }
    }

    pub const fn entity_id(self) -> &'static str {
        match self {
            Self::Sign => "minecraft:sign",
            Self::HangingSign => "minecraft:hanging_sign",
        }
    }

    fn of_entity(tag: &Tag) -> Option<Self> {
        let id = tag.get("id")?.as_str()?;
        [Self::Sign, Self::HangingSign]
            .into_iter()
            .find(|kind| kind.entity_id() == id)
    }
}

/// One side of a sign.
#[derive(Debug, Clone, PartialEq)]
pub struct SignSide {
    /// Text components; what a player writes is plain text.
    messages: Vec<Tag>,
    pub color: &'static str,
    pub glowing: bool,
    /// Its other tags, written back unchanged.
    other: BTreeMap<String, Tag>,
}

impl Default for SignSide {
    fn default() -> Self {
        Self {
            messages: vec![Tag::String(String::new()); LINES],
            color: DEFAULT_COLOR,
            glowing: false,
            other: BTreeMap::new(),
        }
    }
}

impl SignSide {
    fn read(tag: Option<Tag>) -> Self {
        let mut side = Self::default();
        let Some(Tag::Compound(tags)) = tag else {
            return side;
        };
        side.other = tags;
        if let Some(Tag::List(messages)) = side.other.remove("messages")
            && messages.len() == LINES
        {
            side.messages = messages;
        }
        if let Some(Tag::String(name)) = side.other.remove("color") {
            let known = COLORS.into_iter().find(|color| *color == name);
            side.color = known.unwrap_or(DEFAULT_COLOR);
        }
        let glowing = side.other.remove("has_glowing_text");
        side.glowing = glowing.and_then(|tag| tag.as_i32()) == Some(1);
        side
    }

    fn tag(&self) -> Tag {
        let mut tags = self.other.clone();
        tags.insert("messages".to_owned(), Tag::List(self.messages.clone()));
        tags.insert("color".to_owned(), Tag::String(self.color.to_owned()));
        let glowing = Tag::Byte(i8::from(self.glowing));
        tags.insert("has_glowing_text".to_owned(), glowing);
        Tag::Compound(tags)
    }

    /// Replaces the text with what a player wrote.
    pub fn write(&mut self, lines: [String; LINES]) {
        self.messages = lines.map(Tag::String).into();
        self.other.remove(FILTERED);
    }

    /// Whether there is anything to read on this side.
    pub fn has_text(&self) -> bool {
        self.messages.iter().any(|message| !is_blank(message))
    }
}

/// Whether a text component shows nothing. In a list with formatted lines, a
/// plain one stands in a compound under an empty name.
fn is_blank(message: &Tag) -> bool {
    match message {
        Tag::String(text) => text.is_empty(),
        Tag::Compound(tags) => tags.iter().all(|(name, value)| {
            matches!(name.as_str(), "" | "text") && value.as_str() == Some("")
        }),
        _ => false,
    }
}

/// The text of a sign.
#[derive(Debug, Clone, PartialEq)]
pub struct Sign {
    pub kind: SignKind,
    pub front: SignSide,
    pub back: SignSide,
    /// Waxed signs cannot be changed.
    pub waxed: bool,
    /// Its other tags, written back unchanged.
    other: BTreeMap<String, Tag>,
}

impl Sign {
    /// A sign nobody has written on.
    pub fn blank(kind: SignKind) -> Self {
        Self {
            kind,
            front: SignSide::default(),
            back: SignSide::default(),
            waxed: false,
            other: BTreeMap::from([
                ("components".to_owned(), compound(&[])),
                ("keepPacked".to_owned(), Tag::Byte(0)),
            ]),
        }
    }

    pub fn side_mut(&mut self, front: bool) -> &mut SignSide {
        if front {
            &mut self.front
        } else {
            &mut self.back
        }
    }

    /// Reads a block entity and its position, if it is a sign.
    pub fn read(tag: &Tag) -> Option<((i32, i32, i32), Self)> {
        let kind = SignKind::of_entity(tag)?;
        let at = |axis| tag.get(axis).and_then(Tag::as_i32);
        let pos = (at("x")?, at("y")?, at("z")?);
        let Tag::Compound(tags) = tag else {
            return None;
        };
        let mut other = tags.clone();
        for known in ["id", "x", "y", "z"] {
            other.remove(known);
        }
        let sign = Self {
            kind,
            front: SignSide::read(other.remove("front_text")),
            back: SignSide::read(other.remove("back_text")),
            waxed: other.remove("is_waxed").and_then(|tag| tag.as_i32()) == Some(1),
            other,
        };
        Some((pos, sign))
    }

    /// The block entity as it stands in a chunk file.
    pub fn tag(&self, (x, y, z): (i32, i32, i32)) -> Tag {
        let mut tags = self.other.clone();
        if let Tag::Compound(shown) = self.client_tag() {
            tags.extend(shown);
        }
        tags.extend(
            [
                ("id", Tag::String(self.kind.entity_id().to_owned())),
                ("x", Tag::Int(x)),
                ("y", Tag::Int(y)),
                ("z", Tag::Int(z)),
            ]
            .map(|(name, tag)| (name.to_owned(), tag)),
        );
        Tag::Compound(tags)
    }

    /// What a client is told about the sign.
    pub fn client_tag(&self) -> Tag {
        compound(&[
            ("front_text", self.front.tag()),
            ("back_text", self.back.tag()),
            ("is_waxed", Tag::Byte(i8::from(self.waxed))),
        ])
    }
}

/// Signs by their position in the world.
pub type Signs = BTreeMap<(i32, i32, i32), Sign>;

/// The signs in the `block_entities` of a chunk's root compound.
pub fn read_signs(chunk: &Tag) -> Signs {
    let entities = chunk.get("block_entities").and_then(Tag::as_list);
    entities
        .unwrap_or_default()
        .iter()
        .filter_map(Sign::read)
        .collect()
}

/// Puts `signs` in the place of those in the chunk's `block_entities`. What
/// else the file has at the position of a sign is left of an earlier block.
pub fn merge_signs(stored: &mut BTreeMap<String, Tag>, signs: &Signs) {
    let mut entities = match stored.remove("block_entities") {
        Some(Tag::List(entities)) => entities,
        _ if signs.is_empty() => return,
        _ => Vec::new(),
    };
    entities.retain(|entity| {
        let at = |axis| entity.get(axis).and_then(Tag::as_i32);
        let replaced = match (at("x"), at("y"), at("z")) {
            (Some(x), Some(y), Some(z)) => signs.contains_key(&(x, y, z)),
            _ => false,
        };
        !replaced && SignKind::of_entity(entity).is_none()
    });
    entities.extend(signs.iter().map(|(pos, sign)| sign.tag(*pos)));
    stored.insert("block_entities".to_owned(), Tag::List(entities));
}

#[cfg(test)]
mod tests;
