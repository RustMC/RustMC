//! Item stacks as the 26.3 save format writes them.
//!
//! Why: inventories, item entities and containers all store stacks in the
//! same compound, so one place translates it.
//! Done: `id`, `count` and every component `item::ItemComponents` models.
//! Not done: other components. A stack that has one is reported as
//! [`Unread`], so its owner can keep the original tag instead of losing it.
//!
//! Sources: player files written by the official 26.3 server for items with
//! each of these components (docs/PROVENANCE.md, player files); minecraft.wiki
//! `Item format` and `Data component format`.

use std::collections::BTreeMap;

use super::nbt::{Tag, compound};
use crate::item::{
    ArmorTrim, DEFAULT_STEW_EFFECT_DURATION_TICKS, ItemComponents, ItemStack, TextComponent,
};

/// Why a stored stack was not read: an unknown item, an invalid value, or a
/// component RustMC does not model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread;

const DAMAGE: &str = "minecraft:damage";
const CUSTOM_NAME: &str = "minecraft:custom_name";
const ITEM_NAME: &str = "minecraft:item_name";
const ENCHANTMENTS: &str = "minecraft:enchantments";
const STORED_ENCHANTMENTS: &str = "minecraft:stored_enchantments";
const REPAIR_COST: &str = "minecraft:repair_cost";
const POTION_CONTENTS: &str = "minecraft:potion_contents";
const TRIM: &str = "minecraft:trim";
const STEW_EFFECTS: &str = "minecraft:suspicious_stew_effects";
const INSTRUMENT: &str = "minecraft:instrument";
const OMINOUS_AMPLIFIER: &str = "minecraft:ominous_bottle_amplifier";

fn string(text: &str) -> Tag {
    Tag::String(text.to_owned())
}

fn number(value: u32) -> Tag {
    Tag::Int(i32::try_from(value).unwrap_or(i32::MAX))
}

fn text_tag(text: &TextComponent) -> Tag {
    match text {
        TextComponent::Literal(text) => string(text),
        TextComponent::Translatable { key } => compound(&[("translate", string(key))]),
    }
}

fn levels_tag(levels: &BTreeMap<String, u8>) -> Tag {
    Tag::Compound(
        levels
            .iter()
            .map(|(name, level)| (name.clone(), Tag::Int(i32::from(*level))))
            .collect(),
    )
}

/// The compound for `stack`, without the slot its container adds.
pub fn stack_tag(stack: &ItemStack) -> Tag {
    let mut tags = BTreeMap::from([
        ("id".to_owned(), string(stack.item())),
        ("count".to_owned(), Tag::Int(i32::from(stack.count()))),
    ]);
    let components = components_tag(stack.components());
    if !components.is_empty() {
        tags.insert("components".to_owned(), Tag::Compound(components));
    }
    Tag::Compound(tags)
}

fn components_tag(components: &ItemComponents) -> BTreeMap<String, Tag> {
    let mut tags = BTreeMap::new();
    let mut put = |name: &str, tag: Option<Tag>| {
        if let Some(tag) = tag {
            tags.insert(name.to_owned(), tag);
        }
    };
    put(DAMAGE, components.damage().map(number));
    put(
        CUSTOM_NAME,
        components.custom_name_component().map(text_tag),
    );
    put(ITEM_NAME, components.item_name_component().map(text_tag));
    for (name, levels) in [
        (ENCHANTMENTS, components.enchantments()),
        (STORED_ENCHANTMENTS, components.stored_enchantments()),
    ] {
        put(name, (!levels.is_empty()).then(|| levels_tag(levels)));
    }
    put(REPAIR_COST, components.repair_cost().map(number));
    put(
        POTION_CONTENTS,
        components
            .potion()
            .map(|potion| compound(&[("potion", string(potion))])),
    );
    put(
        TRIM,
        components.trim().map(|trim| {
            compound(&[
                ("pattern", string(trim.pattern())),
                ("material", string(trim.material())),
            ])
        }),
    );
    let effects = components.suspicious_stew_effects();
    put(
        STEW_EFFECTS,
        (!effects.is_empty()).then(|| {
            Tag::List(
                effects
                    .iter()
                    .map(|effect| {
                        compound(&[
                            ("id", string(effect.id())),
                            ("duration", number(effect.duration_ticks())),
                        ])
                    })
                    .collect(),
            )
        }),
    );
    put(INSTRUMENT, components.instrument().map(string));
    put(
        OMINOUS_AMPLIFIER,
        components
            .ominous_bottle_amplifier()
            .map(|amplifier| Tag::Int(i32::from(amplifier))),
    );
    tags
}

/// Reads a stored stack; `max_stack` gives an item's stack size, or `None`
/// for an item that does not exist.
pub fn read_stack(tag: &Tag, max_stack: impl Fn(&str) -> Option<u16>) -> Result<ItemStack, Unread> {
    let id = tag.get("id").and_then(Tag::as_str).ok_or(Unread)?;
    // The official server leaves a count of 1 in; older files may omit it.
    let count = match tag.get("count") {
        Some(count) => count
            .as_i32()
            .and_then(|count| u16::try_from(count).ok())
            .ok_or(Unread)?,
        None => 1,
    };
    let stack = ItemStack::try_new(id, count, max_stack(id).ok_or(Unread)?).map_err(|_| Unread)?;
    match tag.get("components") {
        None => Ok(stack),
        Some(Tag::Compound(tags)) => stack
            .with_components(read_components(tags)?)
            .map_err(|_| Unread),
        Some(_) => Err(Unread),
    }
}

fn read_components(tags: &BTreeMap<String, Tag>) -> Result<ItemComponents, Unread> {
    let mut components = ItemComponents::new();
    for (name, tag) in tags {
        match name.as_str() {
            DAMAGE => components = components.with_damage(natural(tag)?),
            CUSTOM_NAME => components = components.with_custom_name(read_text(tag)?),
            ITEM_NAME => components = components.with_item_name(read_text(tag)?),
            REPAIR_COST => components = components.with_repair_cost(natural(tag)?),
            ENCHANTMENTS => components
                .set_enchantments(read_levels(tag)?)
                .map_err(|_| Unread)?,
            STORED_ENCHANTMENTS => components
                .set_stored_enchantments(read_levels(tag)?)
                .map_err(|_| Unread)?,
            POTION_CONTENTS => {
                let [potion] = strings(tag, ["potion"])?;
                components
                    .set_potion(Some(potion.to_owned()))
                    .map_err(|_| Unread)?;
            }
            TRIM => {
                let [pattern, material] = strings(tag, ["pattern", "material"])?;
                let trim = ArmorTrim::try_new(pattern, material).map_err(|_| Unread)?;
                components = components.with_trim(trim);
            }
            STEW_EFFECTS => {
                for effect in tag.as_list().ok_or(Unread)? {
                    let id = effect.get("id").and_then(Tag::as_str).ok_or(Unread)?;
                    let duration = match effect.get("duration") {
                        Some(duration) => natural(duration)?,
                        None => DEFAULT_STEW_EFFECT_DURATION_TICKS,
                    };
                    components
                        .add_suspicious_stew_effect(id, duration)
                        .map_err(|_| Unread)?;
                }
            }
            INSTRUMENT => {
                let instrument = tag.as_str().ok_or(Unread)?;
                components
                    .set_instrument(Some(instrument.to_owned()))
                    .map_err(|_| Unread)?;
            }
            OMINOUS_AMPLIFIER => {
                let amplifier = u8::try_from(natural(tag)?).map_err(|_| Unread)?;
                components
                    .set_ominous_bottle_amplifier(Some(amplifier))
                    .map_err(|_| Unread)?;
            }
            _ => return Err(Unread),
        }
    }
    Ok(components)
}

fn natural(tag: &Tag) -> Result<u32, Unread> {
    tag.as_i32()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(Unread)
}

/// The named strings of a compound that holds nothing else.
fn strings<'a, const N: usize>(tag: &'a Tag, names: [&str; N]) -> Result<[&'a str; N], Unread> {
    let mut found = [""; N];
    for (slot, name) in found.iter_mut().zip(names) {
        *slot = tag.get(name).and_then(Tag::as_str).ok_or(Unread)?;
    }
    match tag {
        Tag::Compound(tags) if tags.len() == N => Ok(found),
        _ => Err(Unread),
    }
}

fn read_text(tag: &Tag) -> Result<TextComponent, Unread> {
    if let Some(text) = tag.as_str() {
        return Ok(TextComponent::literal(text));
    }
    strings(tag, ["translate"]).map(|[key]| TextComponent::translatable(key))
}

fn read_levels(tag: &Tag) -> Result<BTreeMap<String, u8>, Unread> {
    let Tag::Compound(tags) = tag else {
        return Err(Unread);
    };
    tags.iter()
        .map(|(name, level)| {
            let level = u8::try_from(natural(level)?).map_err(|_| Unread)?;
            Ok((name.clone(), level))
        })
        .collect()
}

#[cfg(test)]
mod tests;
