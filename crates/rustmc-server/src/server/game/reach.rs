//! Server-side reach distance for block actions, as the official server
//! measures it.
//!
//! Why: a client must not break, place against, or use blocks out of reach.
//! Done: distance from the standing (`1.62`) or sneaking (`1.27`) eye position
//! to the closest point of the block's unit box, against
//! `block_interaction_range + 1.0` (`5.5` Survival, `6.0` Creative).
//! Not done, on purpose: a line-of-sight check. The official 26.3 server does
//! not test for walls between the player and the block (#174), so RustMC does
//! not either.
//! Not done yet: the interaction range comes from constants until entity
//! attributes exist (`block_interaction_range` default 4.5, Creative +0.5,
//! plus the measured server margin of 1.0); a changed attribute is not
//! honoured (#227). Poses other than standing and sneaking (swimming, crawling and
//! gliding 0.4, sleeping 0.2) are not tracked, so their eye height is wrong.
//! Exactly at the limit: measured 5.49 accepted and 5.51 refused; a distance
//! of exactly 5.5 was not measured, and is accepted here.
//!
//! Sources: distance boundaries and sneaking eye height measured directly on
//! the official Java 26.3 server (docs/PROVENANCE.md); minecraft.wiki
//! `Attribute` (`block_interaction_range`) and `Player` (eye height).

use crate::server::join::GameMode;

/// Eye height of a standing player in blocks.
pub const EYE_HEIGHT: f64 = 1.62;
/// Eye height of a sneaking player in blocks (verified on Official 26.3).
pub const SNEAK_EYE_HEIGHT: f64 = 1.27;
/// Default `block_interaction_range` attribute in Survival/Adventure.
pub const SURVIVAL_REACH: f64 = 4.5;
/// Creative mode `block_interaction_range`.
pub const CREATIVE_REACH: f64 = 5.0;
/// Vanilla server reach allowance on top of `block_interaction_range`
/// (verified on Official 26.3: `5.5` Survival, `6.0` Creative to block AABB).
pub const REACH_ALLOWANCE: f64 = 1.0;

/// Eye height above the feet: standing or sneaking. Other poses (swimming,
/// crawling, gliding 0.4; sleeping 0.2) are not tracked yet.
pub fn eye_height(sneaking: bool) -> f64 {
    if sneaking {
        SNEAK_EYE_HEIGHT
    } else {
        EYE_HEIGHT
    }
}

/// Eye coordinates from feet position and sneaking flag.
pub fn eye_position(feet: [f64; 3], sneaking: bool) -> [f64; 3] {
    [feet[0], feet[1] + eye_height(sneaking), feet[2]]
}

/// The interaction range of `game_mode`, before the server margin.
pub fn interaction_range(game_mode: GameMode) -> f64 {
    match game_mode {
        GameMode::Creative => CREATIVE_REACH,
        _ => SURVIVAL_REACH,
    }
}

/// Squared distance from `eye` to the closest point of the unit box of the
/// block at `(x, y, z)`; zero when the eye is inside it.
pub fn distance_sq_to_block(eye: [f64; 3], (x, y, z): (i32, i32, i32)) -> f64 {
    let lower = [f64::from(x), f64::from(y), f64::from(z)];
    eye.iter()
        .zip(lower)
        .map(|(&e, low)| {
            let d = e - e.clamp(low, low + 1.0);
            d * d
        })
        .sum()
}

/// Whether `target`'s unit bounding box is within reach from the player's eyes.
pub fn within_reach(
    feet: [f64; 3],
    sneaking: bool,
    game_mode: GameMode,
    target: (i32, i32, i32),
) -> bool {
    let reach = interaction_range(game_mode) + REACH_ALLOWANCE;
    distance_sq_to_block(eye_position(feet, sneaking), target) <= reach * reach
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aabb_reach_matches_official_26_3_boundaries() {
        // Measured on Official 26.3 with target at (10, 101, 5):
        // Survival OK at x=4.51, blocked at x=4.49; Creative OK at 4.01, blocked at 3.99.
        assert!(within_reach(
            [4.51, 100.0, 5.5],
            false,
            GameMode::Survival,
            (10, 101, 5)
        ));
        assert!(!within_reach(
            [4.49, 100.0, 5.5],
            false,
            GameMode::Survival,
            (10, 101, 5)
        ));
        assert!(within_reach(
            [4.01, 100.0, 5.5],
            false,
            GameMode::Creative,
            (10, 101, 5)
        ));
        assert!(!within_reach(
            [3.99, 100.0, 5.5],
            false,
            GameMode::Creative,
            (10, 101, 5)
        ));

        // Overhead sneaking vs standing measured on Official 26.3:
        // y=107 reachable standing (eye 101.62, dist 5.38), out of reach sneaking (eye 101.27, dist 5.73).
        assert!(within_reach(
            [5.5, 100.0, 5.5],
            false,
            GameMode::Survival,
            (5, 107, 5)
        ));
        assert!(!within_reach(
            [5.5, 100.0, 5.5],
            true,
            GameMode::Survival,
            (5, 107, 5)
        ));
        assert!(within_reach(
            [5.5, 100.0, 5.5],
            true,
            GameMode::Survival,
            (5, 106, 5)
        ));
    }
}
