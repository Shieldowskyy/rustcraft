//! Rare 3x1 chunk (`48x16` blocks) ocean Grand Galleon flagship generator.
//! Spawns in open Ocean/DeepOcean (~1 per ~10k world chunks) with curved hull, gun deck, brig, and 3 masts.

use crate::features::blocks::BlockId;
use crate::features::world::biome::Biome;
use crate::features::world::chunk::{Chunk, CHUNK_BLOCKS_LEN};
use crate::features::world::constants::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};

use super::galleon_rigging::{
    place_forecastle_and_bowsprit, place_masts_and_sails, place_quarterdeck_and_cabin,
};
use super::terrain::{get_biome_at, get_height_at, hash_coords, set_blk};

/// Region grid size for rare ocean Grand Galleons (`36x36` chunks, `1/3` active * ~30% ocean ≈ ~1 per ~10k chunks).
pub const GALLEON_REGION_CHUNKS: i32 = 36;
const GALLEON_SEA_Y: i32 = 20;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GalleonStyle {
    RoyalFlagship,
    NavalFrigate,
    CorsairGalleon,
}

#[derive(Copy, Clone, Debug)]
pub(super) struct GalleonPalette {
    pub hull: BlockId,
    pub rib: BlockId,
    pub deck: BlockId,
    pub stairs: BlockId,
    pub sail_main: BlockId,
    pub sail_stripe: BlockId,
    pub banner: BlockId,
    pub trim: BlockId,
}

impl GalleonStyle {
    fn palette(self) -> GalleonPalette {
        match self {
            Self::RoyalFlagship => GalleonPalette {
                hull: BlockId::SprucePlanks,
                rib: BlockId::SpruceWood,
                deck: BlockId::Planks,
                stairs: BlockId::SpruceStairs,
                sail_main: BlockId::WhiteWool,
                sail_stripe: BlockId::RedWool,
                banner: BlockId::RedWool,
                trim: BlockId::GoldBlock,
            },
            Self::NavalFrigate => GalleonPalette {
                hull: BlockId::SprucePlanks,
                rib: BlockId::Wood,
                deck: BlockId::BirchPlanks,
                stairs: BlockId::WoodenStairs,
                sail_main: BlockId::WhiteWool,
                sail_stripe: BlockId::BlueWool,
                banner: BlockId::BlueWool,
                trim: BlockId::IronBlock,
            },
            Self::CorsairGalleon => GalleonPalette {
                hull: BlockId::SprucePlanks,
                rib: BlockId::SpruceWood,
                deck: BlockId::SprucePlanks,
                stairs: BlockId::SpruceStairs,
                sail_main: BlockId::BlackWool,
                sail_stripe: BlockId::WhiteWool,
                banner: BlockId::BlackWool,
                trim: BlockId::GoldBlock,
            },
        }
    }
}

/// Checks whether a `36x36` chunk region hosts a rare 3x1 chunk ocean Grand Galleon.
/// Returns `(center_cx, center_cz, sea_y, style)`.
pub fn galleon_in_region(rx: i32, rz: i32, seed: u32) -> Option<(i32, i32, i32, GalleonStyle)> {
    let h = hash_coords(rx, rz, seed.wrapping_add(0x4741_4C4C));
    // DLACZEGO: 36x36 region with 1/3 activation across ~30-35% deep ocean yields ~1 galleon per ~10k chunks.
    if h % 3 != 0 {
        return None;
    }
    let c_cx =
        rx * GALLEON_REGION_CHUNKS + 2 + ((h >> 4) % (GALLEON_REGION_CHUNKS as u32 - 4)) as i32;
    let c_cz =
        rz * GALLEON_REGION_CHUNKS + 2 + ((h >> 16) % (GALLEON_REGION_CHUNKS as u32 - 4)) as i32;

    // Require open ocean with deep seabed across the entire 3-chunk hull footprint.
    for ox in -1..=1 {
        let wx = (c_cx + ox) * CHUNK_SIZE_X + 8;
        let wz = c_cz * CHUNK_SIZE_Z + 8;
        let (biome, cont) = get_biome_at(wx, wz, seed);
        if !matches!(biome, Biome::Ocean | Biome::DeepOcean) {
            return None;
        }
        if get_height_at(wx, wz, seed, biome, cont) > 16 {
            return None;
        }
    }
    let style = match (h >> 24) % 3 {
        0 => GalleonStyle::RoyalFlagship,
        1 => GalleonStyle::NavalFrigate,
        _ => GalleonStyle::CorsairGalleon,
    };
    Some((c_cx, c_cz, GALLEON_SEA_Y, style))
}

/// Returns `(dx, sea_y, style)` if chunk `(cx, cz)` belongs to a 3x1 ocean Grand Galleon (`dx in -1..=1`).
pub fn galleon_chunk_part(cx: i32, cz: i32, seed: u32) -> Option<(i32, i32, GalleonStyle)> {
    let rx = cx.div_euclid(GALLEON_REGION_CHUNKS);
    let rz = cz.div_euclid(GALLEON_REGION_CHUNKS);
    let (c_cx, c_cz, sea_y, style) = galleon_in_region(rx, rz, seed)?;
    let dx = cx - c_cx;
    if cz == c_cz && (-1..=1).contains(&dx) {
        Some((dx, sea_y, style))
    } else {
        None
    }
}

/// Unified `48x16` galleon-space writer clipped seamlessly to chunk `dx in -1..=1`.
pub(super) struct GalleonStamp<'a> {
    blocks: &'a mut [u8],
    fluid_meta: &'a mut Option<Vec<u8>>,
    gx0: i32,
    pub sea_y: i32,
}

impl<'a> GalleonStamp<'a> {
    fn new(blocks: &'a mut [u8], fluid_meta: &'a mut Option<Vec<u8>>, dx: i32, sea_y: i32) -> Self {
        Self {
            blocks,
            fluid_meta,
            gx0: (dx + 1) * CHUNK_SIZE_X,
            sea_y,
        }
    }

    #[inline(always)]
    pub(super) fn set(&mut self, gx: i32, y: i32, gz: i32, blk: BlockId) {
        let lx = gx - self.gx0;
        if (0..CHUNK_SIZE_X).contains(&lx)
            && (0..CHUNK_SIZE_Y).contains(&y)
            && (0..CHUNK_SIZE_Z).contains(&gz)
        {
            set_blk(self.blocks, lx, y, gz, blk);
            if let Some(fm) = self.fluid_meta.as_mut() {
                fm[Chunk::index(lx, y, gz)] = 0;
            }
        }
    }

    #[inline(always)]
    pub(super) fn set_meta(&mut self, gx: i32, y: i32, gz: i32, blk: BlockId, meta: u8) {
        let lx = gx - self.gx0;
        if (0..CHUNK_SIZE_X).contains(&lx)
            && (0..CHUNK_SIZE_Y).contains(&y)
            && (0..CHUNK_SIZE_Z).contains(&gz)
        {
            set_blk(self.blocks, lx, y, gz, blk);
            if meta != 0 || self.fluid_meta.is_some() {
                let fm = self.fluid_meta.get_or_insert_with(|| vec![0u8; CHUNK_BLOCKS_LEN]);
                fm[Chunk::index(lx, y, gz)] = meta;
            }
        }
    }

    pub(super) fn fill(
        &mut self,
        x0: i32,
        x1: i32,
        y0: i32,
        y1: i32,
        z0: i32,
        z1: i32,
        blk: BlockId,
    ) {
        let cx0 = x0.max(self.gx0);
        let cx1 = x1.min(self.gx0 + CHUNK_SIZE_X - 1);
        let cy0 = y0.max(0);
        let cy1 = y1.min(CHUNK_SIZE_Y - 1);
        let cz0 = z0.max(0);
        let cz1 = z1.min(CHUNK_SIZE_Z - 1);
        if cx0 > cx1 || cy0 > cy1 || cz0 > cz1 {
            return;
        }
        for gx in cx0..=cx1 {
            let lx = gx - self.gx0;
            for gz in cz0..=cz1 {
                for y in cy0..=cy1 {
                    set_blk(self.blocks, lx, y, gz, blk);
                    if let Some(fm) = self.fluid_meta.as_mut() {
                        fm[Chunk::index(lx, y, gz)] = 0;
                    }
                }
            }
        }
    }
}

pub(super) fn hull_half_width(gx: i32) -> Option<i32> {
    match gx {
        7 => Some(0),
        8 => Some(1),
        9..=10 => Some(2),
        11..=12 => Some(3),
        13..=14 => Some(4),
        15..=17 => Some(5),
        18..=36 => Some(6),
        37..=39 => Some(5),
        40..=41 => Some(4),
        42..=43 => Some(3),
        _ => None,
    }
}

/// Stamps one chunk (`dx in -1..=1`) of the 3x1 ocean Grand Galleon.
pub(super) fn place_galleon_chunk(
    blocks: &mut [u8],
    fluid_meta: &mut Option<Vec<u8>>,
    dx: i32,
    sea_y: i32,
    style: GalleonStyle,
) {
    let p = style.palette();
    let mut s = GalleonStamp::new(blocks, fluid_meta, dx, sea_y);

    // Clear airspace above waterline
    s.fill(0, 47, sea_y + 1, sea_y + 28, 0, 15, BlockId::Air);
    place_hull_and_lower_decks(&mut s, &p);
    place_forecastle_and_bowsprit(&mut s, &p);
    place_quarterdeck_and_cabin(&mut s, &p);
    place_masts_and_sails(&mut s, &p);
}

fn place_hull_and_lower_decks(s: &mut GalleonStamp<'_>, p: &GalleonPalette) {
    let sy = s.sea_y;
    let cz = 8;

    for gx in 7..=43 {
        let Some(hw) = hull_half_width(gx) else { continue };
        let bow_or_stern = gx == 7 || gx == 43;
        let is_rib = gx % 4 == 0;

        for dz in -hw..=hw {
            let gz = cz + dz;
            let adz = dz.abs();
            let edge = adz == hw || bow_or_stern;

            // Submerged keel (`sy - 5`) and lower cargo hold floor (`sy - 4`)
            if adz <= (hw - 2).max(0) {
                s.set(gx, sy - 5, gz, p.rib);
            }
            if adz <= (hw - 1).max(0) {
                let inner_edge = adz == (hw - 1).max(0) || bow_or_stern;
                s.set(gx, sy - 4, gz, if inner_edge { p.rib } else { p.hull });
            }
            // Lower Cargo Hold (`sy - 3 ..= sy - 2`)
            for dy in -3..=-2 {
                if edge {
                    s.set(gx, sy + dy, gz, if is_rib { p.rib } else { p.hull });
                } else {
                    s.set(gx, sy + dy, gz, BlockId::Air);
                }
            }
            // Gun Deck floor (`sy - 1`) & Gun Deck (`sy ..= sy + 1`)
            s.set(gx, sy - 1, gz, if edge { p.rib } else { p.deck });
            for dy in 0..=1 {
                if edge {
                    s.set(gx, sy + dy, gz, if is_rib { p.rib } else { p.hull });
                } else {
                    s.set(gx, sy + dy, gz, BlockId::Air);
                }
            }
            // Main Weather Deck (`sy + 2`) & waist railing (`sy + 3`)
            s.set(gx, sy + 2, gz, if edge { p.rib } else { p.deck });
            if edge && (15..=34).contains(&gx) {
                let rail = if adz == hw && gx % 3 == 0 {
                    BlockId::IronBars
                } else {
                    p.hull
                };
                s.set(gx, sy + 3, gz, rail);
            }
        }
    }

    // Gun Deck cannons (`DarkStone` barrels) + `IronBars` gunports along port & starboard
    for &gx in &[17, 21, 25, 29, 33] {
        let hw = hull_half_width(gx).unwrap_or(5);
        for side in [-1, 1] {
            let wall_z = cz + side * hw;
            s.set(gx, sy + 1, wall_z, BlockId::IronBars);
            s.set(gx, sy, wall_z - side, BlockId::DarkStone);
            s.set(gx, sy, wall_z - side * 2, p.rib);
        }
        s.set(gx, sy + 1, cz, BlockId::Torch);
    }

    // Central deck hatch & ladder descending through Gun Deck into the Lower Cargo Hold
    s.set(20, sy + 2, cz, BlockId::Air);
    s.set(20, sy - 1, cz, BlockId::Air);
    for dy in -3..=2 {
        s.set(20, sy + dy, cz, BlockId::Ladder);
    }

    // Lower Cargo Hold: treasure chests, bullion crates, and wall-to-wall IronBars Ship's Brig
    s.set(17, sy - 3, 6, BlockId::Chest);
    s.set(17, sy - 3, 10, BlockId::Chest);
    s.set(25, sy - 3, 6, BlockId::Chest);
    s.set(25, sy - 3, 10, p.trim);
    s.set(26, sy - 3, 10, BlockId::IronBlock);
    s.set(18, sy - 2, cz, BlockId::Torch);
    s.set(26, sy - 2, cz, BlockId::Torch);
    s.fill(28, 28, sy - 3, sy - 2, 3, 13, BlockId::IronBars);
    s.set(31, sy - 3, 8, BlockId::Chest);
    s.set(31, sy - 2, 6, BlockId::Torch);
}

#[cfg(test)]
mod tests {
    use crate::features::blocks::{BlockId, STAIR_FACING_EAST, STAIR_FACING_WEST};
    use crate::features::world::chunk::Chunk;
    use crate::features::world::constants::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};

    use super::{
        galleon_chunk_part, galleon_in_region, place_galleon_chunk, GalleonStyle, GALLEON_SEA_Y,
    };

    fn stamp_full_galleon(style: GalleonStyle) -> Vec<(Vec<u8>, Option<Vec<u8>>)> {
        let mut chunks = Vec::with_capacity(3);
        for dx in -1..=1 {
            let mut blocks = vec![0u8; (CHUNK_SIZE_X * CHUNK_SIZE_Y * CHUNK_SIZE_Z) as usize];
            let mut fluid_meta = None;
            place_galleon_chunk(&mut blocks, &mut fluid_meta, dx, GALLEON_SEA_Y, style);
            chunks.push((blocks, fluid_meta));
        }
        chunks
    }

    fn ship_block(chunks: &[(Vec<u8>, Option<Vec<u8>>)], gx: i32, y: i32, gz: i32) -> BlockId {
        let idx = (gx / CHUNK_SIZE_X) as usize;
        let lx = gx % CHUNK_SIZE_X;
        BlockId::from_u8(chunks[idx].0[Chunk::index(lx, y, gz)])
    }

    fn ship_meta(chunks: &[(Vec<u8>, Option<Vec<u8>>)], gx: i32, y: i32, gz: i32) -> u8 {
        let idx = (gx / CHUNK_SIZE_X) as usize;
        let lx = gx % CHUNK_SIZE_X;
        chunks[idx].1.as_ref().map_or(0, |fm| fm[Chunk::index(lx, y, gz)])
    }

    #[test]
    fn galleon_spans_3x1_chunks_with_masts_brig_framed_doors_and_oriented_stairs() {
        let chunks = stamp_full_galleon(GalleonStyle::RoyalFlagship);
        let sy = GALLEON_SEA_Y;

        // Main mast, bowsprit figurehead, ship's brig IronBars, & captain's chests
        assert_eq!(ship_block(&chunks, 23, sy + 20, 8), BlockId::SpruceWood);
        assert_eq!(ship_block(&chunks, 6, sy + 3, 8), BlockId::GoldBlock);
        assert_eq!(ship_block(&chunks, 28, sy - 3, 8), BlockId::IronBars);
        assert_eq!(ship_block(&chunks, 41, sy + 3, 6), BlockId::Chest);
        // Starboard anchor chain hangs outside the hull without breaching it
        assert_eq!(ship_block(&chunks, 9, sy, 11), BlockId::IronBars);
        assert_eq!(ship_block(&chunks, 9, sy, 10), BlockId::SprucePlanks);

        // Forecastle stairs ascend West (`-X`) and Quarterdeck stairs ascend East (`+X`)
        assert_eq!(ship_meta(&chunks, 17, sy + 3, 8), STAIR_FACING_WEST);
        assert_eq!(ship_meta(&chunks, 16, sy + 4, 8), STAIR_FACING_WEST);
        for step in 0..4 {
            assert_eq!(ship_meta(&chunks, 30 + step, sy + 3 + step, 4), STAIR_FACING_EAST);
            assert_eq!(ship_meta(&chunks, 30 + step, sy + 3 + step, 12), STAIR_FACING_EAST);
        }

        // Every door on the galleon must have a solid opaque lintel and solid wall jambs
        let is_jamb = |b: BlockId| b.is_opaque() || b == BlockId::Door;
        let mut door_blocks = 0usize;
        for gx in 1..47 {
            for gz in 1..15 {
                for y in (sy - 5)..=(sy + 12) {
                    if ship_block(&chunks, gx, y, gz) != BlockId::Door {
                        continue;
                    }
                    door_blocks += 1;
                    let above = ship_block(&chunks, gx, y + 1, gz);
                    if above != BlockId::Door {
                        assert!(above.is_opaque(), "Galleon door at ({gx},{y},{gz}) missing lintel");
                    }
                    let ns_framed = is_jamb(ship_block(&chunks, gx, y, gz - 1))
                        && is_jamb(ship_block(&chunks, gx, y, gz + 1));
                    assert!(ns_framed, "Galleon door at ({gx},{y},{gz}) missing jambs");
                }
            }
        }
        assert_eq!(door_blocks, 4);

        // Region spawning covers all 3 chunks (`dx in -1..=1`) when an ocean region activates
        let mut found = None;
        'scan: for rx in -8..=8 {
            for rz in -8..=8 {
                if let Some((c_cx, c_cz, _, _)) = galleon_in_region(rx, rz, 42) {
                    found = Some((c_cx, c_cz));
                    break 'scan;
                }
            }
        }
        let (c_cx, c_cz) = found.expect("expected at least one ocean galleon across scanned regions");
        for dx in -1..=1 {
            assert!(galleon_chunk_part(c_cx + dx, c_cz, 42).is_some());
        }
        assert!(galleon_chunk_part(c_cx - 2, c_cz, 42).is_none());
        assert!(galleon_chunk_part(c_cx + 2, c_cz, 42).is_none());
    }
}
