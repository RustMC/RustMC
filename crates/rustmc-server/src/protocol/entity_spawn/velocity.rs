//! The compact form of velocities (`LpVec3`), in blocks per tick.
//!
//! Why: entities that move as they appear, such as thrown items, would
//! otherwise jump to their first position update on the client.
//! Done: encoding and decoding. Not done: nothing known.
//!
//! Layout: one zero byte for a vector at rest; otherwise 48 bits that hold a
//! 2-bit scale, a flag for more scale bits, and three 15-bit parts of the
//! scale between -1 and 1. Two low bytes come first, then the upper four as a
//! big-endian integer, then the rest of the scale as a VarInt.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Data types` (LpVec3);
//! velocities of items thrown and dropped on the official 26.3 server
//! (docs/PROVENANCE.md, thrown items).

use super::{EntityProtocolError, read_varint, write_varint};

/// Largest value of a part; 15 bits hold one more, which is unused.
const PART_MAX: f64 = 32_766.0;
const PART_MASK: u64 = 0x7fff;
/// Below this every part would round to zero.
const SMALLEST: f64 = 1.0 / 32_767.0;
const LARGEST: f64 = 17_179_869_183.0;
const SCALE_BITS: u64 = 0b11;
const MORE_SCALE: u64 = 0b100;
/// Where the x, y and z parts start.
const SHIFTS: [u32; 3] = [3, 18, 33];

/// Appends `velocity`; parts that are not numbers count as zero.
pub fn put_velocity(velocity: [f64; 3], out: &mut Vec<u8>) {
    let clean = velocity.map(|v| {
        if v.is_nan() {
            0.0
        } else {
            v.clamp(-LARGEST, LARGEST)
        }
    });
    let largest = clean.iter().fold(0.0f64, |most, v| most.max(v.abs()));
    if largest < SMALLEST {
        out.push(0);
        return;
    }
    let scale = largest.ceil();
    let whole = scale as u64;
    let mut bits = whole & SCALE_BITS;
    if whole != bits {
        bits |= MORE_SCALE;
    }
    for (value, shift) in clean.iter().zip(SHIFTS) {
        let part = ((value / scale * 0.5 + 0.5) * PART_MAX).round() as u64;
        bits |= part << shift;
    }
    out.extend([bits as u8, (bits >> 8) as u8]);
    out.extend(((bits >> 16) as u32).to_be_bytes());
    if bits & MORE_SCALE != 0 {
        write_varint((whole >> 2) as i32, out);
    }
}

/// Reads a velocity and the number of bytes it took.
pub fn read_velocity(data: &[u8]) -> Result<([f64; 3], usize), EntityProtocolError> {
    let eof = EntityProtocolError::UnexpectedEof;
    if *data.first().ok_or(eof.clone())? == 0 {
        return Ok(([0.0; 3], 1));
    }
    let [low, middle, high @ ..] = data.get(..6).ok_or(eof.clone())? else {
        return Err(eof);
    };
    let high = u32::from_be_bytes(high.try_into().map_err(|_| eof)?);
    let bits = u64::from(high) << 16 | u64::from(*middle) << 8 | u64::from(*low);
    let mut scale = bits & SCALE_BITS;
    let mut length = 6;
    if bits & MORE_SCALE != 0 {
        let (more, n) = read_varint(&data[length..])?;
        scale |= u64::from(more as u32) << 2;
        length += n;
    }
    let part = |shift: u32| {
        let part = ((bits >> shift & PART_MASK) as f64).min(PART_MAX);
        (part * 2.0 / PART_MAX - 1.0) * scale as f64
    };
    Ok((SHIFTS.map(part), length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn velocities_round_trip_within_their_precision() {
        for velocity in [
            [0.0, 0.0, 0.0],
            [0.0123, 0.1074, 0.303],
            [-0.26, 0.31, -0.004],
            [3.9, -78.4, 0.5],
        ] {
            let mut bytes = Vec::new();
            put_velocity(velocity, &mut bytes);
            let (read, length) = read_velocity(&bytes).expect("velocity");
            assert_eq!(length, bytes.len());
            let precision = velocity.iter().fold(1.0f64, |m, v| m.max(v.abs())).ceil() / PART_MAX;
            for (a, b) in velocity.iter().zip(read) {
                assert!((a - b).abs() <= precision, "{a} {b}");
            }
        }
        let mut bytes = Vec::new();
        put_velocity([f64::NAN, 0.0, 1e-6], &mut bytes);
        assert_eq!(bytes, [0]);
    }

    #[test]
    fn a_throw_of_the_official_server_reads_as_one() {
        // A stone thrown level and towards +Z: about 0.3 along z, 0.1 up.
        let bytes = [0x09, 0xfe, 0xa6, 0x27, 0x1b, 0x01];
        let ([x, y, z], length) = read_velocity(&bytes).expect("velocity");
        assert_eq!(length, 6);
        assert!(x.abs() < 0.02, "{x}");
        assert!((0.0..0.2).contains(&y), "{y}");
        assert!((0.28..0.32).contains(&z), "{z}");
        assert!(read_velocity(&bytes[..5]).is_err());
        assert!(read_velocity(&[]).is_err());
    }
}
