//! Wild-biome 2x2 Grand Ruin architectural builders (`JungleSanctuary` and `FrostBastion`).
//! Stamps overgrown jungle temple complexes and shattered alpine/frozen bastions via `RuinStamp`.

use crate::features::blocks::BlockId;

use super::grand_ruins::RuinStamp;
use super::terrain::hash_coords_3d;

/// Variant 3: 32x32 Overgrown Jungle Sanctuary with mossy walls, water pools, vine canopies, and lower vault.
pub(super) fn build_jungle_sanctuary(s: &mut RuinStamp<'_>) {
    let by = s.by;
    s.fill(3, 28, by - 5, by - 1, 3, 28, BlockId::Stone);
    s.fill(3, 28, by + 1, by + 13, 3, 28, BlockId::Air);

    // Mossy stone terrace & shallow reflecting pools
    for gx in 3..=28 {
        for gz in 3..=28 {
            let blk = s.weathered_stone(gx, by, gz, BlockId::MossyCobblestone, BlockId::Stone, BlockId::Mud);
            s.set(gx, by, gz, blk);
        }
    }
    s.fill(6, 11, by, by, 6, 11, BlockId::Water);
    s.fill(20, 25, by, by, 20, 25, BlockId::Water);

    // Ruined outer sanctuary perimeter with overgrown foliage drapes
    for gx in 4..=27 {
        for gz in 4..=27 {
            let edge = gx == 4 || gx == 27 || gz == 4 || gz == 27;
            if !edge || ((14..=17).contains(&gx) && (gz == 4 || gz == 27)) {
                continue;
            }
            let h = 3 + (hash_coords_3d(gx, 61, gz, s.seed) % 4) as i32;
            for dy in 1..=h {
                let b = if dy == h && hash_coords_3d(gx, dy, gz, s.seed) % 2 == 0 {
                    BlockId::JungleLeaves
                } else {
                    s.weathered_stone(
                        gx,
                        by + dy,
                        gz,
                        BlockId::MossyCobblestone,
                        BlockId::Cobblestone,
                        BlockId::Stone,
                    )
                };
                s.set(gx, by + dy, gz, b);
            }
        }
    }

    // Stepped central temple sanctuary (x=10..=21, z=10..=21)
    s.fill(10, 21, by + 1, by + 1, 10, 21, BlockId::MossyCobblestone);
    s.fill(11, 20, by + 2, by + 6, 11, 20, BlockId::Air);
    for gx in 11..=20 {
        for gz in 11..=20 {
            let wall = gx == 11 || gx == 20 || gz == 11 || gz == 20;
            let door = (15..=16).contains(&gx) && (gz == 11 || gz == 20);
            if wall && !door {
                let h = 4 + (hash_coords_3d(gx, 83, gz, s.seed) % 4) as i32;
                for dy in 2..=(1 + h) {
                    let b = s.weathered_stone(
                        gx,
                        by + dy,
                        gz,
                        BlockId::MossyCobblestone,
                        BlockId::Stone,
                        BlockId::Cobblestone,
                    );
                    s.set(gx, by + dy, gz, b);
                }
            }
        }
    }
    // Overgrown jungle canopy & moss slabs on top of sanctuary
    for gx in 11..=20 {
        for gz in 11..=20 {
            if hash_coords_3d(gx, by + 7, gz, s.seed) % 3 != 0 {
                let top = if hash_coords_3d(gx, by + 8, gz, s.seed) % 2 == 0 {
                    BlockId::JungleLeaves
                } else {
                    BlockId::MossyCobblestoneSlab
                };
                s.set(gx, by + 7, gz, top);
            }
        }
    }
    // Interior shrine altar + hidden lower vault chest
    s.fill(14, 17, by + 2, by + 2, 14, 17, BlockId::MossyCobblestone);
    s.set(15, by + 3, 15, BlockId::Chest);
    s.set(16, by + 3, 15, BlockId::CraftingTable);
    s.set(14, by + 3, 16, BlockId::Torch);
    s.fill(13, 18, by - 3, by - 1, 13, 18, BlockId::Air);
    s.fill(12, 19, by - 4, by - 4, 12, 19, BlockId::MossyCobblestone);
    s.set(16, by - 3, 16, BlockId::Chest);
    s.set(14, by - 3, 14, BlockId::MossyCobblestone);
    s.set(15, by - 3, 14, BlockId::Torch);
    s.set(13, by + 1, 13, BlockId::Air);
    s.set(13, by, 13, BlockId::Air);
    for dy in -3..=1 {
        s.set(13, by + dy, 14, BlockId::Ladder);
    }
}

/// Variant 4: 32x32 Shattered Alpine/Frozen Bastion with twin crumbling towers, darkstone walls, and icy vault.
pub(super) fn build_frost_bastion(s: &mut RuinStamp<'_>) {
    let by = s.by;
    s.fill(3, 28, by - 5, by - 1, 3, 28, BlockId::DarkStone);
    s.fill(3, 28, by + 1, by + 15, 3, 28, BlockId::Air);

    // Frost-cracked stone & ice courtyard floor
    for gx in 3..=28 {
        for gz in 3..=28 {
            let blk = s.weathered_stone(gx, by, gz, BlockId::DarkStone, BlockId::Stone, BlockId::Ice);
            s.set(gx, by, gz, blk);
        }
    }

    // Thick breached fortress curtain walls (x=4..=27, z=4..=27)
    for gx in 4..=27 {
        for gz in 4..=27 {
            let edge = gx == 4 || gx == 27 || gz == 4 || gz == 27;
            if !edge || ((14..=17).contains(&gx) && gz == 27) {
                continue;
            }
            let h = 4 + (hash_coords_3d(gx, 149, gz, s.seed) % 5) as i32;
            for dy in 1..=h {
                let b = s.weathered_stone(
                    gx,
                    by + dy,
                    gz,
                    BlockId::DarkStone,
                    BlockId::DarkCobblestone,
                    BlockId::Stone,
                );
                s.set(gx, by + dy, gz, b);
            }
            if hash_coords_3d(gx, by + h + 1, gz, s.seed) % 2 == 0 {
                s.set(gx, by + h + 1, gz, BlockId::Snow);
            }
        }
    }

    // Two half-collapsed corner guard towers (NW and NE)
    for &(tx, tz) in &[(4, 4), (21, 4)] {
        for gx in tx..=(tx + 6) {
            for gz in tz..=(tz + 6) {
                if gx == tx || gx == tx + 6 || gz == tz || gz == tz + 6 {
                    let th = 8 + (hash_coords_3d(gx, 173, gz, s.seed) % 5) as i32;
                    for dy in 1..=th {
                        if gx == tx + 3 && gz == tz + 6 && dy <= 2 {
                            continue;
                        }
                        let b = if dy > 9 && hash_coords_3d(gx, dy, gz, s.seed) % 3 == 0 {
                            BlockId::Ice
                        } else {
                            s.weathered_stone(
                                gx,
                                by + dy,
                                gz,
                                BlockId::DarkStone,
                                BlockId::BlackStone,
                                BlockId::Stone,
                            )
                        };
                        s.set(gx, by + dy, gz, b);
                    }
                }
            }
        }
        s.fill(tx + 1, tx + 5, by + 5, by + 5, tz + 1, tz + 5, BlockId::SprucePlanks);
    }
    // Ladder & loot in NW tower
    s.set(5, by + 5, 9, BlockId::Air);
    for dy in 1..=5 {
        s.set(5, by + dy, 9, BlockId::Ladder);
    }
    s.set(8, by + 6, 6, BlockId::Chest);
    s.set(7, by + 6, 6, BlockId::MossyCobblestone);
    s.set(6, by + 6, 8, BlockId::Torch);

    // Central darkstone ritual brazier + iron-barred frost vault
    s.sunken_lava_pit(15, by + 1, 16, BlockId::BlackStone);
    for &(px, pz) in &[(12, 13), (18, 13), (12, 19), (18, 19)] {
        s.pillar(px, by + 1, 5, pz, BlockId::DarkStone);
        s.set(px, by + 6, pz, BlockId::DarkStoneStairs);
    }
    s.fill(13, 17, by + 1, by + 4, 8, 10, BlockId::DarkStone);
    s.fill(14, 16, by + 1, by + 3, 9, 9, BlockId::Air);
    s.set(15, by + 1, 10, BlockId::IronBars);
    s.set(15, by + 2, 10, BlockId::IronBars);
    s.set(15, by + 1, 9, BlockId::Chest);
    s.set(14, by + 1, 9, BlockId::MossyCobblestone);
    s.set(16, by + 2, 9, BlockId::Torch);
}
