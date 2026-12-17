//! Structured data component values carried by [`ItemComponents`](super::ItemComponents).
//!
//! Why: `ItemComponents` models the typed per-item components needed by the
//! slot codec, crafting recipes (dyed leather armor, fireworks, maps, written
//! books, suspicious stews), and persistence without exceeding file-size limits.
//! Done: `ArmorTrim`, `TextComponent`, `SuspiciousStewEffect`, `FireworkShape`,
//! `FireworkExplosion`, `Fireworks`, `WrittenBookPage`, and `WrittenBookContent`.
//! Not done: banner patterns, pot decorations, and other unmodeled components.
//!
//! Sources: minecraft.wiki `Data component format` (26.3), `Text component
//! format`, and direct wire measurements on the official 26.3 server
//! (`docs/PROVENANCE.md`).

use super::{
    DEFAULT_STEW_EFFECT_DURATION_TICKS, ItemComponents, ItemComponentsError, valid_item_id,
};

/// Maximum valid generation value for `minecraft:written_book_content`
/// (`0 = original`, `1 = copy of original`, `2 = copy of copy`, `3 = tattered`).
pub const MAX_BOOK_GENERATION: u32 = 3;

/// Armor trim pattern and material stored in an item's `minecraft:trim` component.
///
/// Source: minecraft.wiki `Data component format` (revision 3903955,
/// `Data component format/trim` revision 3685746):
/// "`minecraft:trim`: Contains the trim applied to this armor piece."
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ArmorTrim {
    pattern: String,
    material: String,
}

impl ArmorTrim {
    /// Constructs a validated [`ArmorTrim`], ensuring `pattern` and `material`
    /// are non-empty namespaced resource locations.
    pub fn try_new(
        pattern: impl Into<String>,
        material: impl Into<String>,
    ) -> Result<Self, ItemComponentsError> {
        let pattern = pattern.into();
        let material = material.into();
        let trim = Self { pattern, material };
        trim.validate()?;
        Ok(trim)
    }

    /// Returns the namespaced trim pattern identifier (for example `"minecraft:coast"`).
    #[must_use]
    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// Returns the namespaced trim material identifier.
    #[must_use]
    pub fn material(&self) -> &str {
        &self.material
    }

    pub(super) fn validate(&self) -> Result<(), ItemComponentsError> {
        if !valid_item_id(&self.pattern) {
            return Err(ItemComponentsError::InvalidTrimPattern);
        }
        if !valid_item_id(&self.material) {
            return Err(ItemComponentsError::InvalidTrimMaterial);
        }
        Ok(())
    }
}

/// Minimal text component for `minecraft:custom_name` and `minecraft:item_name`,
/// modeling plain literal strings and unparameterized translation keys.
///
/// Sources (minecraft.wiki `Text component format` revision 3862222):
/// - String / `{"text": ...}`: `"A string containing plain text to display directly."`
/// - `{"translate": ...}`: `"A translation identifier, corresponding to the identifiers
///   found in loaded language files."`
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TextComponent {
    /// Plain literal text (`"..."` or `{"text": "..."}`).
    Literal(String),
    /// Translation key (`{"translate": key}`).
    Translatable { key: String },
}

impl TextComponent {
    /// Constructs a plain literal text component.
    #[must_use]
    pub fn literal(text: impl Into<String>) -> Self {
        Self::Literal(text.into())
    }

    /// Constructs a translatable text component from a translation key.
    #[must_use]
    pub fn translatable(key: impl Into<String>) -> Self {
        Self::Translatable { key: key.into() }
    }

    /// Returns the plain text if this component is [`TextComponent::Literal`].
    #[must_use]
    pub fn as_literal(&self) -> Option<&str> {
        match self {
            Self::Literal(text) => Some(text),
            Self::Translatable { .. } => None,
        }
    }

    /// Returns the translation key if this component is [`TextComponent::Translatable`].
    #[must_use]
    pub fn translation_key(&self) -> Option<&str> {
        match self {
            Self::Translatable { key } => Some(key),
            Self::Literal(_) => None,
        }
    }
}

impl From<String> for TextComponent {
    fn from(text: String) -> Self {
        Self::Literal(text)
    }
}

impl From<&str> for TextComponent {
    fn from(text: &str) -> Self {
        Self::Literal(text.to_owned())
    }
}

/// Single status effect entry stored in `minecraft:suspicious_stew_effects`.
///
/// Source: minecraft.wiki `Data component format/suspicious stew effects` (revision 3277335):
/// "`minecraft:suspicious_stew_effects`: A list of unamplified mob effects given to the player
/// or mob upon consuming this item (normally a suspicious stew)."
/// "`id`: The ID of the effect. `duration`: The duration of the effect in ticks. Defaults to 160."
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SuspiciousStewEffect {
    id: String,
    duration_ticks: u32,
}

impl SuspiciousStewEffect {
    /// Constructs a validated [`SuspiciousStewEffect`], ensuring `id` is a
    /// non-empty namespaced resource location.
    pub fn try_new(
        id: impl Into<String>,
        duration_ticks: u32,
    ) -> Result<Self, ItemComponentsError> {
        let entry = Self {
            id: id.into(),
            duration_ticks,
        };
        entry.validate()?;
        Ok(entry)
    }

    /// Constructs a validated [`SuspiciousStewEffect`] using
    /// [`DEFAULT_STEW_EFFECT_DURATION_TICKS`] (`160`).
    pub fn with_default_duration(id: impl Into<String>) -> Result<Self, ItemComponentsError> {
        Self::try_new(id, DEFAULT_STEW_EFFECT_DURATION_TICKS)
    }

    /// Returns the namespaced mob effect identifier (for example `"minecraft:night_vision"`).
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the effect duration in ticks.
    #[must_use]
    pub const fn duration_ticks(&self) -> u32 {
        self.duration_ticks
    }

    pub(super) fn validate(&self) -> Result<(), ItemComponentsError> {
        if !valid_item_id(&self.id) {
            return Err(ItemComponentsError::InvalidEffectId);
        }
        Ok(())
    }
}

/// Firework star explosion shape (`minecraft:firework_explosion` shape enum,
/// wire IDs `0..=4` measured on official 26.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FireworkShape {
    #[default]
    SmallBall = 0,
    LargeBall = 1,
    Star = 2,
    Creeper = 3,
    Burst = 4,
}

impl FireworkShape {
    /// Converts a protocol VarInt enum value (`0..=4`) into a [`FireworkShape`].
    #[must_use]
    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            0 => Some(Self::SmallBall),
            1 => Some(Self::LargeBall),
            2 => Some(Self::Star),
            3 => Some(Self::Creeper),
            4 => Some(Self::Burst),
            _ => None,
        }
    }

    /// Converts a recipe shape name (`"small_ball"`, `"large_ball"`, `"star"`,
    /// `"creeper"`, `"burst"`) into a [`FireworkShape`].
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "small_ball" => Some(Self::SmallBall),
            "large_ball" => Some(Self::LargeBall),
            "star" => Some(Self::Star),
            "creeper" => Some(Self::Creeper),
            "burst" => Some(Self::Burst),
            _ => None,
        }
    }

    /// Protocol VarInt enum value (`0..=4`).
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }
}

/// One explosion stored in `minecraft:firework_explosion` or inside `minecraft:fireworks`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct FireworkExplosion {
    pub shape: FireworkShape,
    pub colors: Vec<i32>,
    pub fade_colors: Vec<i32>,
    pub has_trail: bool,
    pub has_twinkle: bool,
}

/// Contents of `minecraft:fireworks` on a firework rocket.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fireworks {
    pub flight_duration: u8,
    pub explosions: Vec<FireworkExplosion>,
}

/// One page in `minecraft:written_book_content`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WrittenBookPage {
    pub raw: TextComponent,
    pub filtered: Option<TextComponent>,
}

/// Contents of `minecraft:written_book_content` on a written book.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WrittenBookContent {
    pub raw_title: String,
    pub filtered_title: Option<String>,
    pub author: String,
    pub generation: u32,
    pub pages: Vec<WrittenBookPage>,
    pub resolved: bool,
}

impl ItemComponents {
    /// Returns the `minecraft:dyed_color` RGB value, if set.
    #[must_use]
    pub fn dyed_color(&self) -> Option<i32> {
        self.dyed_color
    }

    /// Sets `minecraft:dyed_color` (24-bit RGB color).
    #[must_use]
    pub fn with_dyed_color(mut self, rgb: i32) -> Self {
        self.dyed_color = Some(rgb);
        self
    }

    /// Sets or clears `minecraft:dyed_color`.
    pub fn set_dyed_color(&mut self, rgb: Option<i32>) {
        self.dyed_color = rgb;
    }

    /// Returns the `minecraft:map_id` value, if set.
    #[must_use]
    pub fn map_id(&self) -> Option<i32> {
        self.map_id
    }

    /// Sets `minecraft:map_id`.
    #[must_use]
    pub fn with_map_id(mut self, map_id: i32) -> Self {
        self.map_id = Some(map_id);
        self
    }

    /// Sets or clears `minecraft:map_id`.
    pub fn set_map_id(&mut self, map_id: Option<i32>) {
        self.map_id = map_id;
    }

    /// Returns `minecraft:firework_explosion`, if set.
    #[must_use]
    pub fn firework_explosion(&self) -> Option<&FireworkExplosion> {
        self.firework_explosion.as_ref()
    }

    /// Sets `minecraft:firework_explosion`.
    #[must_use]
    pub fn with_firework_explosion(mut self, explosion: FireworkExplosion) -> Self {
        self.firework_explosion = Some(explosion);
        self
    }

    /// Sets or clears `minecraft:firework_explosion`.
    pub fn set_firework_explosion(&mut self, explosion: Option<FireworkExplosion>) {
        self.firework_explosion = explosion;
    }

    /// Returns `minecraft:fireworks`, if set.
    #[must_use]
    pub fn fireworks(&self) -> Option<&Fireworks> {
        self.fireworks.as_ref()
    }

    /// Sets `minecraft:fireworks`.
    #[must_use]
    pub fn with_fireworks(mut self, fireworks: Fireworks) -> Self {
        self.fireworks = Some(fireworks);
        self
    }

    /// Sets or clears `minecraft:fireworks`.
    pub fn set_fireworks(&mut self, fireworks: Option<Fireworks>) {
        self.fireworks = fireworks;
    }

    /// Returns `minecraft:written_book_content`, if set.
    #[must_use]
    pub fn written_book_content(&self) -> Option<&WrittenBookContent> {
        self.written_book_content.as_ref()
    }

    /// Sets `minecraft:written_book_content`.
    #[must_use]
    pub fn with_written_book_content(mut self, content: WrittenBookContent) -> Self {
        self.written_book_content = Some(content);
        self
    }

    /// Sets or clears `minecraft:written_book_content`.
    pub fn set_written_book_content(&mut self, content: Option<WrittenBookContent>) {
        self.written_book_content = content;
    }
}
