//! Very rare Floating Island sky structures generated high in the 128-block Overworld.
//! Features 6 distinct terrain & silhouette variants (`MeadowRuins`, `AlpineCrag`, `DesertOasis`,
//! `CherryTerrace`, `SwampWillow`, `ObsidianSpire`), guaranteed sky loot, and optional ruined Rether portals.

use crate::features::blocks::BlockId;
use crate::features::world::constants::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};

use super::floating_island_landmarks::{
    stamp_alpine_crag, stamp_cherry_terrace, stamp_desert_oasis, stamp_meadow_ruins,
    stamp_obsidian_spire, stamp_swamp_willow,
};
use super::terrain::{hash_coords, hash_coords_3d, set_blk};

/// Region grid spacing in chunks for Floating Islands (`64x64`, `1/9` activation = ~1 per ~36.9k chunks,
/// ~3.8x rarer than the legacy `44x44` / `1/5` rate so sky islands remain rare landmarks).
pub const FLOATING_ISLAND_REGION_CHUNKS: i32 = 64;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FloatingIslandVariant {
    MeadowRuins,
    AlpineCrag,
    DesertOasis,
    CherryTerrace,
    SwampWillow,
    ObsidianSpire,
}

impl FloatingIslandVariant {
    pub const ALL: [Self; 6] = [
        Self::MeadowRuins,
        Self::AlpineCrag,
        Self::DesertOasis,
        Self::CherryTerrace,
        Self::SwampWillow,
        Self::ObsidianSpire,
    ];
}

/// Deterministically selects the terrain & landmark variant for a Floating Island at chunk `(cx, cz)`.
pub fn floating_island_variant(cx: i32, cz: i32, seed: u32) -> FloatingIslandVariant {
    let h = hash_coords(cx, cz, seed.wrapping_add(0x4953_4C44));
    FloatingIslandVariant::ALL[(h as usize) % FloatingIslandVariant::ALL.len()]
}

/// Checks if a `64x64` chunk region spawns a very rare Floating Island.
/// Returns `(cx, cz, top_y, has_ruined_portal)`.
pub fn floating_island_in_region(rx: i32, rz: i32, seed: u32) -> Option<(i32, i32, i32, bool)> {
    let h = hash_coords(rx, rz, seed.wrapping_add(0x464C_4F54));
    // DLACZEGO: 1/9 across 64x64 regions (~1 per 36,864 chunks) prevents unobstructed sky islands
    // from appearing in every horizon while remaining findable via `/locate floating_island`.
    if h % 9 != 0 {
        return None;
    }
    let icx = rx * FLOATING_ISLAND_REGION_CHUNKS
        + 3
        + ((h >> 4) % (FLOATING_ISLAND_REGION_CHUNKS as u32 - 6)) as i32;
    let icz = rz * FLOATING_ISLAND_REGION_CHUNKS
        + 3
        + ((h >> 16) % (FLOATING_ISLAND_REGION_CHUNKS as u32 - 6)) as i32;
    let top_y = (82 + ((h >> 8) % 16) as i32).min(CHUNK_SIZE_Y - 20);
    // Roughly 40% of meadow/volcanic floating islands carry a ruined Rether portal
    let has_portal = ((h >> 24) % 100) < 40;
    Some((icx, icz, top_y, has_portal))
}

/// Stamps a sculpted floating sky island inside chunk `(cx, cz)` at `top_y`, picking its terrain
/// variant deterministically from `(cx, cz, seed)`.
pub(super) fn place_floating_island(
    blocks: &mut [u8],
    cx: i32,
    top_y: i32,
    cz: i32,
    has_portal: bool,
    seed: u32,
) {
    let variant = floating_island_variant(cx, cz, seed);
    place_floating_island_variant(blocks, cx, top_y, cz, variant, has_portal, seed);
}

/// Stamps a specific `FloatingIslandVariant` terrain body and surface landmark into `blocks`.
pub(super) fn place_floating_island_variant(
    blocks: &mut [u8],
    cx: i32,
    top_y: i32,
    cz: i32,
    variant: FloatingIslandVariant,
    has_portal: bool,
    seed: u32,
) {
    let max_r = match variant {
        FloatingIslandVariant::AlpineCrag | FloatingIslandVariant::ObsidianSpire => 6.2_f32,
        FloatingIslandVariant::SwampWillow => 6.8_f32,
        _ => 6.5_f32,
    };

    // 1. Sculpt variant-specific 3D island topography (surface contour + under-spire + rock strata)
    for lx in 1..(CHUNK_SIZE_X - 1) {
        for lz in 1..(CHUNK_SIZE_Z - 1) {
            let dx = (lx - 8) as f32;
            let dz = (lz - 8) as f32;
            let jitter = ((hash_coords(cx * 16 + lx, cz * 16 + lz, seed.wrapping_add(1709)) & 15)
                as f32
                / 15.0
                - 0.5)
                * 1.25;
            let dist = (dx * dx + dz * dz).sqrt() + jitter;
            if dist > max_r {
                continue;
            }
            let frac = (1.0 - dist / max_r).clamp(0.0, 1.0);
            let spire = (hash_coords(lx, lz, seed.wrapping_add(9011)) % 3) as i32;

            let (surf_y, depth) = match variant {
                FloatingIslandVariant::MeadowRuins => {
                    let bump = if frac > 0.65 && lx > 9 { 1 } else { 0 };
                    let d = (2.0 + frac * frac * 10.0) as i32 + if frac > 0.45 { spire } else { 0 };
                    (top_y + bump, d)
                }
                FloatingIslandVariant::AlpineCrag => {
                    // Asymmetric snowy peak rising +3 toward the north-east crest with deep spire below
                    let peak_d = (((lx - 10) as f32).hypot((lz - 6) as f32) / 5.5).clamp(0.0, 1.0);
                    let lift = ((1.0 - peak_d) * 3.2).round() as i32;
                    let d = (3.0 + frac * frac * 13.0) as i32 + if frac > 0.35 { spire + 1 } else { 0 };
                    (top_y + lift, d)
                }
                FloatingIslandVariant::DesertOasis => {
                    // Flat stratified mesa plateau with a shallow bowl in the center
                    let d = (2.0 + frac * 7.5) as i32;
                    (top_y, d)
                }
                FloatingIslandVariant::CherryTerrace => {
                    // Two-tier stepped garden terrace: west lower tier (+0), east upper terrace (+2)
                    let lift = if lx >= 9 { 2 } else if lx == 8 { 1 } else { 0 };
                    let d = (2.0 + frac * frac * 9.0) as i32 + if frac > 0.5 { spire } else { 0 };
                    (top_y + lift, d)
                }
                FloatingIslandVariant::SwampWillow => {
                    // Wide depressed bog bowl with mossy overhang and shallow under-belly
                    let dip = if dist < 3.4 { -1 } else { 0 };
                    let d = (2.0 + frac * frac * 7.0) as i32;
                    (top_y + dip, d)
                }
                FloatingIslandVariant::ObsidianSpire => {
                    // Dual-ridge volcanic crag with jagged needle-like obsidian roots
                    let ridge = if (lx - 8).abs() >= 3 && frac > 0.25 { 2 } else if frac > 0.55 { 1 } else { 0 };
                    let d = (3.0 + frac * frac * 14.0) as i32 + spire;
                    (top_y + ridge, d)
                }
            };

            let (top_blk, sub_blk) = surface_blocks(variant, surf_y - top_y, lx, lz, seed);
            set_blk(blocks, lx, surf_y, lz, top_blk);
            if depth >= 2 {
                set_blk(blocks, lx, surf_y - 1, lz, sub_blk);
            }
            if depth >= 3 {
                set_blk(blocks, lx, surf_y - 2, lz, sub_blk);
            }
            for d in 3..=depth {
                let y = surf_y - d;
                let h = hash_coords_3d(cx * 16 + lx, y, cz * 16 + lz, seed);
                let blk = underbody_block(variant, y, h);
                set_blk(blocks, lx, y, lz, blk);
            }

            // Hanging icicles (AlpineCrag) or mossy vine tendrils (SwampWillow)
            if variant == FloatingIslandVariant::AlpineCrag && frac > 0.25 && spire == 0 {
                let icicle_len = 1 + (hash_coords(lx, lz, seed.wrapping_add(4411)) % 3) as i32;
                for k in 1..=icicle_len {
                    set_blk(blocks, lx, surf_y - depth - k, lz, BlockId::Ice);
                }
            } else if variant == FloatingIslandVariant::SwampWillow && frac < 0.45 && spire == 0 {
                let vine_len = 2 + (hash_coords(lx, lz, seed.wrapping_add(5521)) % 4) as i32;
                for k in 1..=vine_len {
                    set_blk(blocks, lx, surf_y - depth - k, lz, BlockId::Leaves);
                }
            }
        }
    }

    // 2. Variant-specific surface landmark, water/foliage features, and guaranteed sky treasure
    match variant {
        FloatingIslandVariant::MeadowRuins => stamp_meadow_ruins(blocks, top_y, has_portal, seed),
        FloatingIslandVariant::AlpineCrag => stamp_alpine_crag(blocks, top_y, seed),
        FloatingIslandVariant::DesertOasis => stamp_desert_oasis(blocks, top_y, seed),
        FloatingIslandVariant::CherryTerrace => stamp_cherry_terrace(blocks, top_y),
        FloatingIslandVariant::SwampWillow => stamp_swamp_willow(blocks, top_y, seed),
        FloatingIslandVariant::ObsidianSpire => stamp_obsidian_spire(blocks, top_y, has_portal, seed),
    }
}

#[inline]
fn surface_blocks(
    variant: FloatingIslandVariant,
    lift: i32,
    lx: i32,
    lz: i32,
    seed: u32,
) -> (BlockId, BlockId) {
    let h = hash_coords(lx, lz, seed.wrapping_add(3037));
    match variant {
        FloatingIslandVariant::MeadowRuins | FloatingIslandVariant::CherryTerrace => {
            (BlockId::Grass, BlockId::Dirt)
        }
        FloatingIslandVariant::AlpineCrag => {
            if lift >= 2 || h % 3 != 0 {
                (BlockId::Snow, BlockId::Stone)
            } else {
                (BlockId::Stone, BlockId::DarkStone)
            }
        }
        FloatingIslandVariant::DesertOasis => (BlockId::Sand, BlockId::Sandstone),
        FloatingIslandVariant::SwampWillow => {
            if h % 3 == 0 {
                (BlockId::Mud, BlockId::Dirt)
            } else {
                (BlockId::Grass, BlockId::Mud)
            }
        }
        FloatingIslandVariant::ObsidianSpire => {
            if h % 4 == 0 {
                (BlockId::Retherrack, BlockId::BlackStone)
            } else if h % 3 == 0 {
                (BlockId::BlackStone, BlockId::DarkStone)
            } else {
                (BlockId::DarkStone, BlockId::BlackStone)
            }
        }
    }
}

#[inline]
fn underbody_block(variant: FloatingIslandVariant, y: i32, h: u32) -> BlockId {
    if h % 29 == 0 {
        return BlockId::EmeraldOre;
    }
    if h % 19 == 0 {
        return BlockId::GoldOre;
    }
    match variant {
        FloatingIslandVariant::DesertOasis => match y.rem_euclid(3) {
            0 => BlockId::Sandstone,
            1 => BlockId::Mud,
            _ => BlockId::Stone,
        },
        FloatingIslandVariant::AlpineCrag => {
            if h % 5 == 0 { BlockId::Ice } else if h % 3 == 0 { BlockId::DarkStone } else { BlockId::Stone }
        }
        FloatingIslandVariant::SwampWillow => {
            if h % 3 == 0 { BlockId::MossyCobblestone } else { BlockId::Stone }
        }
        FloatingIslandVariant::ObsidianSpire => {
            if h % 7 == 0 { BlockId::Obsidian } else if h % 2 == 0 { BlockId::BlackStone } else { BlockId::DarkStone }
        }
        _ => {
            if h % 3 == 0 { BlockId::DarkStone } else { BlockId::Stone }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::world::chunk::CHUNK_BLOCKS_LEN;

    fn count_blk(blocks: &[u8], target: BlockId) -> usize {
        let id = target.to_u8();
        blocks.iter().filter(|&&b| b == id).count()
    }

    #[test]
    fn all_six_floating_island_variants_generate_distinct_terrain_and_sky_loot() {
        let expected_markers = [
            (FloatingIslandVariant::MeadowRuins, BlockId::Grass),
            (FloatingIslandVariant::AlpineCrag, BlockId::Snow),
            (FloatingIslandVariant::DesertOasis, BlockId::Sandstone),
            (FloatingIslandVariant::CherryTerrace, BlockId::CherryLeaves),
            (FloatingIslandVariant::SwampWillow, BlockId::Mud),
            (FloatingIslandVariant::ObsidianSpire, BlockId::Obsidian),
        ];
        for (variant, marker) in expected_markers {
            let mut blocks = vec![BlockId::Air.to_u8(); CHUNK_BLOCKS_LEN];
            place_floating_island_variant(&mut blocks, 4, 90, -7, variant, false, 133742);
            assert!(
                count_blk(&blocks, marker) > 0,
                "FloatingIsland {:?} should contain signature terrain block {:?}",
                variant,
                marker
            );
            assert!(
                count_blk(&blocks, BlockId::Chest) >= 1,
                "FloatingIsland {:?} must place a sky treasure chest",
                variant
            );
            assert!(
                count_blk(&blocks, BlockId::EmeraldBlock) >= 1,
                "FloatingIsland {:?} must place EmeraldBlock relic for FloatingIsland loot detection",
                variant
            );
        }
    }

    #[test]
    fn floating_islands_are_rare_across_64x64_regions() {
        assert!(FLOATING_ISLAND_REGION_CHUNKS >= 60);
        let mut hits = 0usize;
        let total = 21 * 21;
        for rx in -10..=10 {
            for rz in -10..=10 {
                if floating_island_in_region(rx, rz, 133742).is_some() {
                    hits += 1;
                }
            }
        }
        assert!(hits > 10 && hits < total / 5, "expected ~1/9 region hit rate, got {hits}/{total}");
    }
}
