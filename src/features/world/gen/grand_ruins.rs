//! Rare 2x2 chunk (`32x32` blocks) Overworld Grand Ruins with 4 biome-matched variants.
//! Stamps `RuinedAbbey`, `DesertZiggurat`, `JungleSanctuary`, and `FrostBastion` seamlessly across chunk borders.

use crate::features::blocks::BlockId;
use crate::features::world::biome::Biome;
use crate::features::world::constants::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};

use super::grand_ruins_wild::{build_frost_bastion, build_jungle_sanctuary};
use super::terrain::{get_biome_at, get_height_at, hash_coords, hash_coords_3d, set_blk};

/// Region grid spacing in chunks for 2x2 Grand Ruins (~1 per ~3,500 land chunks).
pub const GRAND_RUIN_REGION_CHUNKS: i32 = 34;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GrandRuinStyle {
    RuinedAbbey,
    DesertZiggurat,
    JungleSanctuary,
    FrostBastion,
}

impl GrandRuinStyle {
    fn from_biome(biome: Biome) -> Option<Self> {
        match biome {
            Biome::Plains
            | Biome::SunflowerPlains
            | Biome::Meadow
            | Biome::Forest
            | Biome::FlowerForest
            | Biome::BirchForest
            | Biome::AutumnForest
            | Biome::CherryGrove
            | Biome::Savanna
            | Biome::SavannaPlateau
            | Biome::Taiga
            | Biome::MegaTaiga => Some(Self::RuinedAbbey),
            Biome::Desert
            | Biome::Badlands
            | Biome::Mesa
            | Biome::MesaPlateau
            | Biome::MesaPlateauForest
            | Biome::MesaBryce => Some(Self::DesertZiggurat),
            Biome::Jungle | Biome::JungleEdge | Biome::DarkForest | Biome::Swamp => {
                Some(Self::JungleSanctuary)
            }
            Biome::Mountain
            | Biome::JaggedPeaks
            | Biome::FrozenPeaks
            | Biome::SnowySlopes
            | Biome::SnowyTundra
            | Biome::SnowyTaiga
            | Biome::IceSpikes
            | Biome::AlpinePeaks
            | Biome::MountainForest
            | Biome::Amplified => Some(Self::FrostBastion),
            _ => None,
        }
    }
}

/// Checks if region `(rx, rz)` spawns a rare 2x2 chunk Grand Ruin.
/// Returns `(origin_cx, origin_cz, base_y, style)` where the ruin spans `origin_cx..=origin_cx+1`, `origin_cz..=origin_cz+1`.
pub fn grand_ruin_in_region(rx: i32, rz: i32, seed: u32) -> Option<(i32, i32, i32, GrandRuinStyle)> {
    let h = hash_coords(rx, rz, seed.wrapping_add(0x5255_494E));
    // ~33% of 34x34 chunk regions on eligible land biomes (~1 per ~3,500 chunks)
    if h % 3 != 0 {
        return None;
    }
    // DLACZEGO: Margin `2..=30` guarantees both `origin` and `origin + 1` stay inside `(rx, rz)`
    // so `grand_ruin_chunk_part` resolves in O(1) without scanning neighbor regions.
    let span = (GRAND_RUIN_REGION_CHUNKS - 5) as u32;
    let ocx = rx * GRAND_RUIN_REGION_CHUNKS + 2 + ((h >> 4) % span) as i32;
    let ocz = rz * GRAND_RUIN_REGION_CHUNKS + 2 + ((h >> 16) % span) as i32;

    let wx = ocx * CHUNK_SIZE_X + 16;
    let wz = ocz * CHUNK_SIZE_Z + 16;
    let (biome, cont) = get_biome_at(wx, wz, seed);
    let style = GrandRuinStyle::from_biome(biome)?;
    let by = get_height_at(wx, wz, seed, biome, cont);
    if !(23..=(CHUNK_SIZE_Y - 24)).contains(&by) {
        return None;
    }
    Some((ocx, ocz, by, style))
}

/// Returns `(dx, dz, base_y, style)` (`dx, dz in 0..=1`) if chunk `(cx, cz)` belongs to a Grand Ruin.
pub fn grand_ruin_chunk_part(cx: i32, cz: i32, seed: u32) -> Option<(i32, i32, i32, GrandRuinStyle)> {
    let rx = cx.div_euclid(GRAND_RUIN_REGION_CHUNKS);
    let rz = cz.div_euclid(GRAND_RUIN_REGION_CHUNKS);
    let (ocx, ocz, by, style) = grand_ruin_in_region(rx, rz, seed)?;
    let dx = cx - ocx;
    let dz = cz - ocz;
    if (0..=1).contains(&dx) && (0..=1).contains(&dz) {
        Some((dx, dz, by, style))
    } else {
        None
    }
}

/// Unified `32x32` ruin-space writer clipped seamlessly to chunk `(dx, dz)` (`0..=1`).
pub(super) struct RuinStamp<'a> {
    blocks: &'a mut [u8],
    gx0: i32,
    gz0: i32,
    pub(super) by: i32,
    pub(super) seed: u32,
}

impl<'a> RuinStamp<'a> {
    fn new(blocks: &'a mut [u8], dx: i32, dz: i32, by: i32, seed: u32) -> Self {
        Self {
            blocks,
            gx0: dx * CHUNK_SIZE_X,
            gz0: dz * CHUNK_SIZE_Z,
            by,
            seed,
        }
    }

    #[inline(always)]
    pub(super) fn set(&mut self, gx: i32, y: i32, gz: i32, blk: BlockId) {
        let lx = gx - self.gx0;
        let lz = gz - self.gz0;
        if (0..CHUNK_SIZE_X).contains(&lx)
            && (0..CHUNK_SIZE_Y).contains(&y)
            && (0..CHUNK_SIZE_Z).contains(&lz)
        {
            set_blk(self.blocks, lx, y, lz, blk);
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
        let cz0 = z0.max(self.gz0);
        let cz1 = z1.min(self.gz0 + CHUNK_SIZE_Z - 1);
        let cy0 = y0.max(1);
        let cy1 = y1.min(CHUNK_SIZE_Y - 1);
        if cx0 > cx1 || cz0 > cz1 || cy0 > cy1 {
            return;
        }
        for gx in cx0..=cx1 {
            let lx = gx - self.gx0;
            for gz in cz0..=cz1 {
                let lz = gz - self.gz0;
                for y in cy0..=cy1 {
                    set_blk(self.blocks, lx, y, lz, blk);
                }
            }
        }
    }

    pub(super) fn pillar(&mut self, gx: i32, y0: i32, h: i32, gz: i32, blk: BlockId) {
        for dy in 0..h {
            self.set(gx, y0 + dy, gz, blk);
        }
    }

    pub(super) fn weathered_stone(
        &self,
        gx: i32,
        y: i32,
        gz: i32,
        primary: BlockId,
        alt: BlockId,
        accent: BlockId,
    ) -> BlockId {
        match hash_coords_3d(gx, y, gz, self.seed) % 7 {
            0 | 1 => alt,
            2 => accent,
            _ => primary,
        }
    }

    pub(super) fn sunken_lava_pit(&mut self, cx: i32, rim_y: i32, cz: i32, rim: BlockId) {
        self.fill(cx - 1, cx + 1, rim_y - 2, rim_y, cz - 1, cz + 1, rim);
        self.set(cx, rim_y - 1, cz, BlockId::Lava);
        self.set(cx, rim_y, cz, BlockId::Air);
    }
}

/// Stamps the active chunk slice `(dx, dz)` of a 2x2 chunk Grand Ruin.
pub(super) fn place_grand_ruin_chunk(
    blocks: &mut [u8],
    dx: i32,
    dz: i32,
    by: i32,
    style: GrandRuinStyle,
    seed: u32,
) {
    let mut s = RuinStamp::new(blocks, dx, dz, by, seed);
    match style {
        GrandRuinStyle::RuinedAbbey => build_ruined_abbey(&mut s),
        GrandRuinStyle::DesertZiggurat => build_desert_ziggurat(&mut s),
        GrandRuinStyle::JungleSanctuary => build_jungle_sanctuary(&mut s),
        GrandRuinStyle::FrostBastion => build_frost_bastion(&mut s),
    }
}

/// Variant 1: 32x32 Crumbling Medieval Stone Abbey with nave arches, bell tower, cloister, and crypt.
fn build_ruined_abbey(s: &mut RuinStamp<'_>) {
    let by = s.by;
    s.fill(3, 28, by - 5, by - 1, 3, 28, BlockId::Cobblestone);
    s.fill(3, 28, by + 1, by + 16, 3, 28, BlockId::Air);

    // Flagstone courtyard & mossy abbey floor
    for gx in 3..=28 {
        for gz in 3..=28 {
            let blk = s.weathered_stone(gx, by, gz, BlockId::Stone, BlockId::MossyCobblestone, BlockId::Cobblestone);
            s.set(gx, by, gz, blk);
        }
    }

    // Perimeter crumbling abbey walls (x=4..=27, z=4..=27) with breached gothic windows & south gate
    for gx in 4..=27 {
        for gz in 4..=27 {
            let edge = gx == 4 || gx == 27 || gz == 4 || gz == 27;
            if !edge {
                continue;
            }
            let south_gate = gz == 27 && (14..=17).contains(&gx);
            let west_breach = gx == 4 && (14..=16).contains(&gz);
            if south_gate || west_breach {
                continue;
            }
            let h = 4 + (hash_coords_3d(gx, 31, gz, s.seed) % 5) as i32;
            let window_col = ((gx == 4 || gx == 27) && gz % 4 == 0) || ((gz == 4 || gz == 27) && gx % 4 == 0);
            for dy in 1..=h {
                if window_col && (2..=4).contains(&dy) {
                    continue;
                }
                let blk = s.weathered_stone(gx, by + dy, gz, BlockId::Cobblestone, BlockId::MossyCobblestone, BlockId::Stone);
                s.set(gx, by + dy, gz, blk);
            }
        }
    }

    // Broken twin cloister colonnades & partial roof ribs along the nave
    for &px in &[9, 13, 18, 22] {
        for &pz in &[10, 15, 20] {
            let ph = 5 + (hash_coords_3d(px, 53, pz, s.seed) % 3) as i32;
            for dy in 1..=ph {
                let b = if dy == 1 || dy == ph { BlockId::MossyCobblestone } else { BlockId::Stone };
                s.set(px, by + dy, pz, b);
            }
        }
    }
    // Surviving nave beam across north chancel
    for gx in 9..=22 {
        if hash_coords_3d(gx, by + 7, 10, s.seed) % 4 != 0 {
            s.set(gx, by + 7, 10, BlockId::MossyCobblestone);
            s.set(gx, by + 8, 10, BlockId::MossyCobblestoneSlab);
        }
    }

    // Collapsed NW bell tower (x=4..=10, z=4..=10) rising to by + 13
    for gx in 4..=10 {
        for gz in 4..=10 {
            if gx == 4 || gx == 10 || gz == 4 || gz == 10 {
                let th = 9 + (hash_coords_3d(gx, 97, gz, s.seed) % 5) as i32;
                for dy in 1..=th {
                    if gx == 10 && gz == 7 && dy <= 2 {
                        continue;
                    }
                    let b = s.weathered_stone(gx, by + dy, gz, BlockId::Stone, BlockId::MossyCobblestone, BlockId::Cobblestone);
                    s.set(gx, by + dy, gz, b);
                }
            }
        }
    }
    s.fill(5, 9, by + 6, by + 6, 5, 9, BlockId::SprucePlanks);
    s.set(5, by + 6, 9, BlockId::Air);
    for dy in 1..=6 {
        s.set(5, by + dy, 9, BlockId::Ladder);
    }
    s.set(8, by + 7, 6, BlockId::Chest);
    s.set(7, by + 7, 6, BlockId::MossyCobblestone);
    s.set(8, by + 7, 8, BlockId::Bookshelf);
    s.set(6, by + 7, 6, BlockId::Torch);

    // North ruined altar dais & buried stone crypt beneath (y = by - 4..by - 1)
    s.fill(13, 18, by + 1, by + 1, 6, 8, BlockId::MossyCobblestone);
    s.set(15, by + 2, 7, BlockId::Glowstone);
    s.set(16, by + 2, 7, BlockId::MossyCobblestoneStairs);
    s.fill(13, 18, by - 4, by - 2, 13, 18, BlockId::Air);
    s.fill(12, 19, by - 5, by - 5, 12, 19, BlockId::Cobblestone);
    s.set(15, by, 15, BlockId::Air);
    s.set(15, by - 1, 15, BlockId::Air);
    for dy in -4..=0 {
        s.set(15, by + dy, 16, BlockId::Ladder);
    }
    s.set(14, by - 4, 14, BlockId::Chest);
    s.set(17, by - 4, 14, BlockId::MossyCobblestone);
    s.set(17, by - 4, 17, BlockId::Torch);
}

/// Variant 2: 32x32 Eroded Desert Sandstone Ziggurat with 3 terraces, obelisks, and inner chamber.
fn build_desert_ziggurat(s: &mut RuinStamp<'_>) {
    let by = s.by;
    s.fill(2, 29, by - 5, by - 1, 2, 29, BlockId::Sandstone);
    s.fill(2, 29, by + 1, by + 14, 2, 29, BlockId::Air);
    s.fill(2, 29, by, by, 2, 29, BlockId::Sand);

    // Three stepped sandstone terraces with natural erosion holes
    for tier in 0..3 {
        let inset = 4 + tier * 3;
        let x0 = inset;
        let x1 = 31 - inset;
        let y0 = by + 1 + tier * 3;
        let y1 = y0 + 2;
        for gx in x0..=x1 {
            for gz in x0..=x1 {
                let outer = gx == x0 || gx == x1 || gz == x0 || gz == x1;
                for y in y0..=y1 {
                    if !outer && y < y1 {
                        continue;
                    }
                    let eroded = hash_coords_3d(gx, y, gz, s.seed) % 9 == 0;
                    if eroded && y == y1 {
                        continue;
                    }
                    let blk = if (gx + gz + y) % 5 == 0 {
                        BlockId::Sand
                    } else {
                        BlockId::Sandstone
                    };
                    s.set(gx, y, gz, blk);
                }
            }
        }
    }

    // Grand cardinal staircases cutting up the ziggurat sides
    for step in 0..9 {
        let y = by + 1 + step;
        for w in 15..=16 {
            s.set(w, y, 28 - step, BlockId::SandstoneStairs);
            s.set(w, y + 1, 28 - step, BlockId::Air);
            s.set(w, y, 3 + step, BlockId::SandstoneStairs);
            s.set(w, y + 1, 3 + step, BlockId::Air);
        }
    }

    // Four weathered sandstone corner obelisks
    for &(ox, oz) in &[(4, 4), (27, 4), (4, 27), (27, 27)] {
        let h = 6 + (hash_coords_3d(ox, 121, oz, s.seed) % 4) as i32;
        s.pillar(ox, by + 1, h, oz, BlockId::Sandstone);
        s.set(ox, by + 1 + h, oz, BlockId::SandstoneSlab);
    }

    // Hollow inner sanctuary chamber (x=11..=20, z=11..=20, y=by+1..=by+7) with collapsed roof
    s.fill(11, 20, by + 1, by + 7, 11, 20, BlockId::Air);
    s.fill(11, 20, by, by, 11, 20, BlockId::Sandstone);
    // Entry tunnel from south staircase
    s.fill(15, 16, by + 1, by + 3, 21, 28, BlockId::Air);
    // Corner interior pillars
    for &(px, pz) in &[(12, 12), (19, 12), (12, 19), (19, 19)] {
        s.pillar(px, by + 1, 6, pz, BlockId::Sandstone);
    }
    // Central sunken lava offering bowl & dual treasure chests
    s.sunken_lava_pit(15, by + 1, 15, BlockId::Sandstone);
    s.set(13, by + 1, 15, BlockId::Chest);
    s.set(18, by + 1, 15, BlockId::Chest);
    s.set(13, by + 2, 13, BlockId::Torch);
    s.set(18, by + 2, 18, BlockId::Torch);
    // Summit broken ring
    s.set(15, by + 10, 12, BlockId::SandstoneStairs);
    s.set(16, by + 10, 12, BlockId::SandstoneStairs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::world::chunk::{Chunk, CHUNK_BLOCKS_LEN};

    fn stamp_full_ruin(style: GrandRuinStyle) -> Vec<Vec<u8>> {
        let mut chunks = Vec::new();
        for dx in 0..=1 {
            for dz in 0..=1 {
                let mut blocks = vec![BlockId::Air.to_u8(); CHUNK_BLOCKS_LEN];
                place_grand_ruin_chunk(&mut blocks, dx, dz, 32, style, 133742);
                chunks.push(blocks);
            }
        }
        chunks
    }

    fn count_block(chunks: &[Vec<u8>], target: BlockId) -> usize {
        let id = target.to_u8();
        chunks.iter().map(|c| c.iter().filter(|&&b| b == id).count()).sum()
    }

    #[test]
    fn all_four_grand_ruin_variants_span_2x2_chunks_with_chests() {
        for style in [
            GrandRuinStyle::RuinedAbbey,
            GrandRuinStyle::DesertZiggurat,
            GrandRuinStyle::JungleSanctuary,
            GrandRuinStyle::FrostBastion,
        ] {
            let chunks = stamp_full_ruin(style);
            for (idx, chunk) in chunks.iter().enumerate() {
                let non_air = chunk.iter().filter(|&&b| b != BlockId::Air.to_u8()).count();
                assert!(
                    non_air > 80,
                    "GrandRuin {:?} chunk slice {idx} should contain masonry (non_air={non_air})",
                    style
                );
            }
            assert!(
                count_block(&chunks, BlockId::Chest) >= 2,
                "GrandRuin {:?} should contain at least 2 treasure chests",
                style
            );
        }
    }

    #[test]
    fn grand_ruin_region_grid_is_rare_and_resolves_2x2_cleanly() {
        let mut found = None;
        for rx in -6..=6 {
            for rz in -6..=6 {
                if let Some((ocx, ocz, _, _)) = grand_ruin_in_region(rx, rz, 133742) {
                    found = Some((ocx, ocz));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        let (ocx, ocz) = found.expect("expected at least one GrandRuin across scanned regions");
        for dx in 0..=1 {
            for dz in 0..=1 {
                let part = grand_ruin_chunk_part(ocx + dx, ocz + dz, 133742);
                assert!(part.is_some(), "missing 2x2 part ({dx}, {dz})");
            }
        }
        assert!(grand_ruin_chunk_part(ocx - 1, ocz, 133742).is_none());
        assert!(grand_ruin_chunk_part(ocx + 2, ocz, 133742).is_none());
        let _ = Chunk::index(0, 0, 0);
    }
}
