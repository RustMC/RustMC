//! NBT for world storage (big-endian, named root tag): the reader used for
//! vanilla saves and the writer used for RustMC's own chunk, player and level
//! files. Only the tag kinds that appear in 26.3 storage are supported; the
//! parser never allocates beyond the input size.
//!
//! Why: all of Minecraft's world files are NBT, and a broken file must give an
//! error, not a crash.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List(Vec<Tag>),
    Compound(BTreeMap<String, Tag>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Tag {
    pub fn get<'a>(&'a self, key: &str) -> Option<&'a Tag> {
        match self {
            Self::Compound(map) => map.get(key),
            _ => None,
        }
    }
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Byte(v) => Some(i32::from(*v)),
            Self::Short(v) => Some(i32::from(*v)),
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_list(&self) -> Option<&[Tag]> {
        match self {
            Self::List(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_long_array(&self) -> Option<&[i64]> {
        match self {
            Self::LongArray(v) => Some(v),
            _ => None,
        }
    }
}

/// Lists and compounds recurse, and every read is bounded by the input size
/// but the nesting is not: a crafted stream of list headers recurses once per
/// six bytes and overflows the stack long before the input runs out.
const MAX_DEPTH: usize = 64;

pub fn parse_root(bytes: &[u8]) -> Result<Tag, String> {
    let mut cur = Reader::new(bytes);
    let kind = cur.u8()?;
    if kind != 10 {
        return Err(format!("root tag must be compound, found type {kind}"));
    }
    cur.skip_string()?;
    Ok(Tag::Compound(cur.compound(1)?))
}

/// Entries of a list that room is made for before they are read.
const MAX_LIST_RESERVE: usize = 1024;

/// Why a tag in a packet cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkNbtError {
    /// The input ends before the tag does.
    Truncated,
    Malformed,
}

/// Reads a tag as packets carry it, its type followed by its content, and says
/// how many bytes it took. `Ok(None)` is the end tag, which stands for nothing.
pub fn parse_network(bytes: &[u8]) -> Result<(Option<Tag>, usize), NetworkNbtError> {
    let mut reader = Reader::new(bytes);
    let tag = match reader.u8() {
        Ok(0) => Ok(None),
        Ok(kind) => reader.payload(kind, 1).map(Some),
        Err(error) => Err(error),
    };
    match tag {
        Ok(tag) => Ok((tag, reader.pos)),
        Err(_) if reader.ran_out => Err(NetworkNbtError::Truncated),
        Err(_) => Err(NetworkNbtError::Malformed),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    /// Something longer than the rest of the input was asked for.
    ran_out: bool,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            ran_out: false,
        }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).ok_or("length overflow")?;
        if end > self.bytes.len() {
            self.ran_out = true;
            return Err("unexpected end of NBT input".to_string());
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn i16(&mut self) -> Result<i16, String> {
        let b = self.take(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }
    fn i32(&mut self) -> Result<i32, String> {
        let b = self.take(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i64(&mut self) -> Result<i64, String> {
        let b = self.take(8)?;
        let mut v = [0u8; 8];
        v.copy_from_slice(b);
        Ok(i64::from_be_bytes(v))
    }
    fn string(&mut self) -> Result<String, String> {
        let len = usize::from(self.u16()?);
        let b = self.take(len)?;
        read_text(b).ok_or_else(|| "invalid text in NBT".to_string())
    }
    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn skip_string(&mut self) -> Result<(), String> {
        let len = usize::from(self.u16()?);
        self.take(len)?;
        Ok(())
    }
    fn payload(&mut self, kind: u8, depth: usize) -> Result<Tag, String> {
        if depth > MAX_DEPTH {
            return Err(format!("NBT nesting exceeds {MAX_DEPTH} levels"));
        }
        Ok(match kind {
            1 => Tag::Byte(self.i8()?),
            2 => Tag::Short(self.i16()?),
            3 => Tag::Int(self.i32()?),
            4 => Tag::Long(self.i64()?),
            5 => Tag::Float(f32::from_bits(self.i32()? as u32)),
            6 => Tag::Double(f64::from_bits(self.i64()? as u64)),
            7 => {
                let len = self.checked_len("byte array")?;
                let b = self.take(len)?;
                Tag::ByteArray(b.iter().map(|v| *v as i8).collect())
            }
            8 => Tag::String(self.string()?),
            9 => {
                let inner = self.u8()?;
                let len = self.checked_len("list")?;
                if inner == 0 && len > 0 {
                    return Err("empty list element type with entries".to_string());
                }
                // The length may be a lie, also of lists in lists.
                let mut items = Vec::with_capacity(len.min(MAX_LIST_RESERVE));
                for _ in 0..len {
                    items.push(self.anonymous(inner, depth + 1)?);
                }
                Tag::List(items)
            }
            10 => Tag::Compound(self.compound(depth)?),
            // The declared length is checked against the bytes that remain
            // before anything is allocated, so a corrupt length cannot ask
            // for more memory than the input holds.
            11 => {
                let len = self.checked_len("int array")?;
                let bytes = self.take_elements(len, 4, "int array")?;
                let (words, _) = bytes.as_chunks::<4>();
                Tag::IntArray(words.iter().map(|w| i32::from_be_bytes(*w)).collect())
            }
            12 => {
                let len = self.checked_len("long array")?;
                let bytes = self.take_elements(len, 8, "long array")?;
                let (words, _) = bytes.as_chunks::<8>();
                Tag::LongArray(words.iter().map(|w| i64::from_be_bytes(*w)).collect())
            }
            other => return Err(format!("unknown NBT tag type {other}")),
        })
    }
    fn take_elements(&mut self, len: usize, size: usize, what: &str) -> Result<&'a [u8], String> {
        let total = len
            .checked_mul(size)
            .ok_or_else(|| format!("{what} length {len} overflows"))?;
        self.take(total)
    }
    fn checked_len(&mut self, what: &str) -> Result<usize, String> {
        let len = self.i32()?;
        usize::try_from(len).map_err(|_| format!("negative {what} length"))
    }
    fn i8(&mut self) -> Result<i8, String> {
        Ok(self.u8()? as i8)
    }
    fn anonymous(&mut self, kind: u8, depth: usize) -> Result<Tag, String> {
        self.payload(kind, depth)
    }
    fn compound(&mut self, depth: usize) -> Result<BTreeMap<String, Tag>, String> {
        let mut map = BTreeMap::new();
        loop {
            let kind = self.u8()?;
            if kind == 0 {
                return Ok(map);
            }
            let name = self.string()?;
            map.insert(name, self.payload(kind, depth + 1)?);
        }
    }
}

/// Reads Java's modified UTF-8: U+0000 takes two bytes, and characters beyond
/// U+FFFF (emoji, for example) are two surrogates of three bytes each. Plain
/// UTF-8 is accepted too, which is the same for all other text.
///
/// Source: the Java SE documentation of `java.io.DataInput`, "Modified UTF-8".
fn read_text(bytes: &[u8]) -> Option<String> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    }
    let mut units = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let [first, tail @ ..] = rest {
        let length = match first {
            0x00..=0x7f => 0,
            0xc0..=0xdf => 1,
            0xe0..=0xef => 2,
            _ => return None,
        };
        let (more, next) = tail.split_at_checked(length)?;
        let mut unit = u16::from(first & [0x7f, 0x1f, 0x0f][length]);
        for byte in more {
            if byte & 0xc0 != 0x80 {
                return None;
            }
            unit = unit << 6 | u16::from(byte & 0x3f);
        }
        // Every character has one spelling, or two names could become one;
        // U+0000 is the only one that takes more bytes than it needs.
        let shortest = [0, 0x80, 0x800][length];
        if unit < shortest && (length, unit) != (1, 0) {
            return None;
        }
        units.push(unit);
        rest = next;
    }
    String::from_utf16(&units).ok()
}

/// Appends a length and the text in Java's modified UTF-8; see [`read_text`].
/// The length has two bytes, so text beyond 65,535 encoded bytes is cut after
/// the last character that fits: a wrong length would damage the whole file.
fn write_text(text: &str, out: &mut Vec<u8>) {
    let start = out.len();
    out.extend_from_slice(&[0, 0]);
    let first = out.len();
    for c in text.chars() {
        let before = out.len();
        for unit in c.encode_utf16(&mut [0; 2]) {
            let low = 0x80 | (*unit & 0x3f) as u8;
            match *unit {
                0x01..=0x7f => out.push(*unit as u8),
                0x00 | 0x80..=0x7ff => out.extend([0xc0 | (*unit >> 6) as u8, low]),
                _ => out.extend([
                    0xe0 | (*unit >> 12) as u8,
                    0x80 | (*unit >> 6 & 0x3f) as u8,
                    low,
                ]),
            }
        }
        if out.len() - first > usize::from(u16::MAX) {
            out.truncate(before);
            break;
        }
    }
    let length = (out.len() - first) as u16;
    out[start..first].copy_from_slice(&length.to_be_bytes());
}

pub fn write_root(compound: &Tag, out: &mut Vec<u8>) {
    out.push(10);
    out.extend_from_slice(&0u16.to_be_bytes());
    write_payload(compound, out);
}

/// Appends a tag as packets carry it: its type, then its content.
pub fn write_network(tag: &Tag, out: &mut Vec<u8>) {
    out.push(tag_kind(tag));
    write_payload(tag, out);
}

pub fn write_payload(tag: &Tag, out: &mut Vec<u8>) {
    match tag {
        Tag::Byte(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Float(v) => out.extend_from_slice(&v.to_bits().to_be_bytes()),
        Tag::Double(v) => out.extend_from_slice(&v.to_bits().to_be_bytes()),
        Tag::ByteArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            out.extend(v.iter().map(|b| *b as u8));
        }
        Tag::String(v) => {
            write_text(v, out);
        }
        Tag::List(items) => {
            // An empty list still has its element type and length.
            let kind = items.first().map_or(0, tag_kind);
            out.push(kind);
            out.extend_from_slice(&(items.len() as i32).to_be_bytes());
            for item in items {
                write_payload(item, out);
            }
        }
        Tag::Compound(map) => {
            for (name, value) in map {
                out.push(tag_kind(value));
                write_text(name, out);
                write_payload(value, out);
            }
            out.push(0);
        }
        Tag::IntArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            for x in v {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
        Tag::LongArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            for x in v {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
    }
}

fn tag_kind(tag: &Tag) -> u8 {
    match tag {
        Tag::Byte(_) => 1,
        Tag::Short(_) => 2,
        Tag::Int(_) => 3,
        Tag::Long(_) => 4,
        Tag::Float(_) => 5,
        Tag::Double(_) => 6,
        Tag::ByteArray(_) => 7,
        Tag::String(_) => 8,
        Tag::List(_) => 9,
        Tag::Compound(_) => 10,
        Tag::IntArray(_) => 11,
        Tag::LongArray(_) => 12,
    }
}

pub fn compound(pairs: &[(&str, Tag)]) -> Tag {
    let mut map = BTreeMap::new();
    for (k, v) in pairs {
        map.insert((*k).to_string(), v.clone());
    }
    Tag::Compound(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_lists_round_trip_wherever_they_stand() {
        let tag = compound(&[
            ("EnderItems", Tag::List(Vec::new())),
            ("Health", Tag::Float(20.0)),
            (
                "nested",
                Tag::List(vec![Tag::List(Vec::new()), Tag::List(vec![Tag::Int(1)])]),
            ),
        ]);
        let mut bytes = Vec::new();
        write_root(&tag, &mut bytes);
        assert_eq!(parse_root(&bytes), Ok(tag));
        let mut empty = Vec::new();
        write_payload(&Tag::List(Vec::new()), &mut empty);
        assert_eq!(empty, [0, 0, 0, 0, 0], "element type and length");
    }

    #[test]
    fn text_uses_javas_modified_utf8() {
        let mut bytes = Vec::new();
        write_payload(&Tag::String("a\0é☃🦀".to_owned()), &mut bytes);
        // The crab is U+1F980, the surrogates D83E and DD80.
        let expected = [
            0x00, 0x0e, b'a', 0xc0, 0x80, 0xc3, 0xa9, 0xe2, 0x98, 0x83, 0xed, 0xa0, 0xbe, 0xed,
            0xb6, 0x80,
        ];
        assert_eq!(bytes, expected);
        assert_eq!(read_text(&bytes[2..]).as_deref(), Some("a\0é☃🦀"));
        assert_eq!(read_text("🦀".as_bytes()).as_deref(), Some("🦀"));
        for damaged in [
            &[0xff][..],
            &[0xc3],
            &[0xe2, 0x98],
            &[0xed, 0xa0, 0xbe],
            &[0xc3, 0x41],
            &[0xc1, 0x81],
            &[0xe0, 0x81, 0x81],
            &[0xe0, 0x80, 0x80],
        ] {
            assert_eq!(read_text(damaged), None);
        }
    }

    #[test]
    fn text_too_long_for_its_length_is_cut_between_characters() {
        // Each crab takes six bytes, so 10,922 of them fit into 65,535.
        let tag = compound(&[
            ("long", Tag::String("🦀".repeat(11_000))),
            ("next", Tag::Int(7)),
        ]);
        let mut bytes = Vec::new();
        write_root(&tag, &mut bytes);
        let read = parse_root(&bytes).expect("readable");
        assert_eq!(read.get("next"), Some(&Tag::Int(7)));
        let cut = read.get("long").and_then(Tag::as_str).expect("text");
        assert_eq!(cut, "🦀".repeat(10_922));
    }

    #[test]
    fn round_trips_every_supported_tag() {
        let root = compound(&[
            ("b", Tag::Byte(-1)),
            ("s", Tag::Short(257)),
            ("i", Tag::Int(-123456)),
            ("l", Tag::Long(i64::MAX)),
            ("f", Tag::Float(0.5)),
            ("d", Tag::Double(-2.25)),
            ("ba", Tag::ByteArray(vec![1, -2, 3])),
            ("st", Tag::String("minecraft:plains".into())),
            ("li", Tag::List(vec![Tag::Int(7), Tag::Int(8)])),
            ("ia", Tag::IntArray(vec![-1, 0, 1])),
            ("la", Tag::LongArray(vec![i64::MIN, 9])),
            ("sub", compound(&[("inner", Tag::Byte(4))])),
        ]);
        let mut bytes = Vec::new();
        write_root(&root, &mut bytes);
        assert_eq!(parse_root(&bytes).unwrap(), root);
    }

    #[test]
    fn rejects_array_lengths_longer_than_the_input() {
        for kind in [11u8, 12] {
            // Root compound holding one array named "a" that claims
            // i32::MAX elements but carries four bytes.
            let mut bytes = vec![10, 0, 0, kind, 0, 1, b'a'];
            bytes.extend(i32::MAX.to_be_bytes());
            bytes.extend([0, 0, 0, 1, 0]);
            assert!(parse_root(&bytes).is_err(), "tag {kind}");
        }
    }

    #[test]
    fn rejects_truncated_and_bad_root_input() {
        assert!(parse_root(&[]).is_err());
        assert!(parse_root(&[2, 0, 0]).is_err());
        let mut bytes = Vec::new();
        write_root(&compound(&[("x", Tag::Int(1))]), &mut bytes);
        bytes.truncate(bytes.len() - 2);
        assert!(parse_root(&bytes).is_err());
    }

    #[test]
    fn nesting_beyond_the_bound_is_a_named_error_not_a_stack_overflow() {
        fn nested(levels: usize) -> Tag {
            let mut tag = Tag::Int(7);
            for _ in 0..levels {
                tag = Tag::List(vec![tag]);
            }
            tag
        }
        // The root compound is depth 1 and its entries are depth 2, so a chain
        // of `levels` lists bottoms out its payload at depth `levels + 2`.
        let mut fits = Vec::new();
        write_root(&compound(&[("v", nested(MAX_DEPTH - 2))]), &mut fits);
        assert!(parse_root(&fits).is_ok());

        let mut one_deeper = Vec::new();
        write_root(&compound(&[("v", nested(MAX_DEPTH - 1))]), &mut one_deeper);
        let error = parse_root(&one_deeper).unwrap_err();
        assert!(error.contains("nesting exceeds"), "{error}");
    }

    #[test]
    fn network_tags_that_end_early_or_nest_too_deep_are_told_apart() {
        let tag = Tag::List(vec![Tag::String("a".to_owned()); 3]);
        let mut bytes = Vec::new();
        write_network(&tag, &mut bytes);
        let whole = bytes.len();
        bytes.push(9);
        assert_eq!(parse_network(&bytes), Ok((Some(tag), whole)));
        assert_eq!(parse_network(&[0]), Ok((None, 1)));
        for end in 0..whole {
            let cut = parse_network(&bytes[..end]);
            assert_eq!(cut, Err(NetworkNbtError::Truncated), "{end}");
        }
        // Lists in lists, each of which claims the greatest length.
        let nested = [9, 0x7f, 0xff, 0xff, 0xff].repeat(10_000);
        let nested = [&[9], &nested[..]].concat();
        assert_eq!(parse_network(&nested), Err(NetworkNbtError::Malformed));
    }
}
