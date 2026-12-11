//! Surface landmarks, water/foliage features, and sky treasure chests for all 6 Floating Island variants.
//! Every variant embeds an `EmeraldBlock` relic beneath its chest for `ChestLootKind::FloatingIsland` detection.

use crate::features::blocks::BlockId;

use super::structures::place_sunken_lava_basin;
use super::terrain::{hash_coords, hash_coords_3d, set_blk};
use super::trees::{
    place_birch_tree, place_ellipsoid_tree, place_pine_tree, place_swamp_tree, place_trunk,
};

fn stamp_ruined_portal(blocks: &mut [u8], top_y: i32, seed: u32) {
    for x in 9..=13 {
        for z in 6..=11 {
            let h = hash_coords(x, z, seed.wrapping_add(6661));
            if h % 3 == 0 {
                set_blk(blocks, x, top_y, z, BlockId::Retherrack);
            } else if h % 3 == 1 {
                set_blk(blocks, x, top_y, z, BlockId::BlackStone);
            }
        }
    }
    for z in 7..=10 {
        set_blk(blocks, 11, top_y + 1, z, BlockId::Obsidian);
    }
    place_trunk(blocks, 11, top_y + 2, 7, 4, BlockId::Obsidian);
    place_trunk(blocks, 11, top_y + 2, 10, 2, BlockId::Obsidian);
    set_blk(blocks, 11, top_y + 5, 8, BlockId::Obsidian);
    set_blk(blocks, 11, top_y + 5, 9, BlockId::GoldBlock);
    set_blk(blocks, 10, top_y + 1, 8, BlockId::BlackStoneStairs);
    set_blk(blocks, 10, top_y + 1, 9, BlockId::Glowstone);
}

pub(super) fn stamp_meadow_ruins(blocks: &mut [u8], top_y: i32, has_portal: bool, seed: u32) {
    for x in 4..=8 {
        for z in 5..=10 {
            let floor_blk = if (x + z) % 3 == 0 {
                BlockId::MossyCobblestone
            } else {
                BlockId::Planks
            };
            set_blk(blocks, x, top_y, z, floor_blk);
            let wall = x == 4 || x == 8 || z == 5 || z == 10;
            if wall && !(x == 8 && (z == 7 || z == 8)) {
                let wh = (hash_coords_3d(x, top_y, z, seed.wrapping_add(441)) % 4) as i32;
                for dy in 1..=wh {
                    let b = if (x == 4 || x == 8) && (z == 5 || z == 10) {
                        BlockId::Wood
                    } else if dy == 1 {
                        BlockId::MossyCobblestone
                    } else {
                        BlockId::Planks
                    };
                    set_blk(blocks, x, top_y + dy, z, b);
                }
            }
        }
    }
    set_blk(blocks, 4, top_y + 4, 5, BlockId::Wood);
    set_blk(blocks, 5, top_y + 4, 5, BlockId::WoodenStairs);
    set_blk(blocks, 4, top_y + 4, 6, BlockId::Planks);
    set_blk(blocks, 5, top_y + 1, 9, BlockId::Chest);
    set_blk(blocks, 6, top_y + 1, 9, BlockId::CraftingTable);
    set_blk(blocks, 5, top_y + 2, 6, BlockId::Torch);
    set_blk(blocks, 5, top_y - 1, 9, BlockId::EmeraldBlock);

    if has_portal {
        stamp_ruined_portal(blocks, top_y, seed);
    } else {
        place_birch_tree(blocks, 11, top_y + 1, 8);
        set_blk(blocks, 10, top_y + 1, 10, BlockId::Torch);
    }
}

pub(super) fn stamp_alpine_crag(blocks: &mut [u8], top_y: i32, seed: u32) {
    for x in 4..=7 {
        for z in 6..=10 {
            set_blk(blocks, x, top_y + 1, z, BlockId::DarkStone);
            set_blk(blocks, x, top_y + 2, z, BlockId::Air);
            set_blk(blocks, x, top_y + 3, z, BlockId::Air);
        }
    }
    for &(px, pz) in &[(4, 6), (7, 6), (4, 10), (7, 10)] {
        let ph = 3 + (hash_coords(px, pz, seed.wrapping_add(7121)) % 2) as i32;
        place_trunk(blocks, px, top_y + 2, pz, ph, BlockId::Stone);
        set_blk(blocks, px, top_y + 2 + ph, pz, BlockId::Snow);
    }
    set_blk(blocks, 5, top_y + 2, 8, BlockId::Chest);
    set_blk(blocks, 5, top_y + 1, 8, BlockId::EmeraldBlock);
    set_blk(blocks, 6, top_y + 2, 8, BlockId::Torch);
    place_pine_tree(blocks, 11, top_y + 3, 7, true);
}

pub(super) fn stamp_desert_oasis(blocks: &mut [u8], top_y: i32, seed: u32) {
    for x in 6..=9 {
        for z in 6..=9 {
            let corner = (x == 6 || x == 9) && (z == 6 || z == 9);
            if !corner {
                set_blk(blocks, x, top_y, z, BlockId::Water);
                set_blk(blocks, x, top_y - 1, z, BlockId::Clay);
            } else {
                set_blk(blocks, x, top_y, z, BlockId::Sandstone);
            }
        }
    }
    for &(ox, oz) in &[(5, 5), (10, 5), (5, 10), (10, 10)] {
        let h = 2 + (hash_coords(ox, oz, seed.wrapping_add(8231)) % 3) as i32;
        place_trunk(blocks, ox, top_y + 1, oz, h, BlockId::Sandstone);
        set_blk(blocks, ox, top_y + 1 + h, oz, BlockId::SandstoneSlab);
    }
    set_blk(blocks, 4, top_y + 1, 8, BlockId::Chest);
    set_blk(blocks, 4, top_y, 8, BlockId::EmeraldBlock);
    set_blk(blocks, 4, top_y + 1, 7, BlockId::Torch);
    place_trunk(blocks, 11, top_y + 1, 9, 2, BlockId::Cactus);
    place_trunk(blocks, 11, top_y + 1, 6, 3, BlockId::Cactus);
}

pub(super) fn stamp_cherry_terrace(blocks: &mut [u8], top_y: i32) {
    for z in 7..=9 {
        set_blk(blocks, 8, top_y + 1, z, BlockId::StoneStairs);
        set_blk(blocks, 9, top_y + 2, z, BlockId::StoneStairs);
    }
    for x in 4..=6 {
        for z in 7..=9 {
            set_blk(blocks, x, top_y, z, BlockId::Water);
            set_blk(blocks, x, top_y - 1, z, BlockId::MossyCobblestone);
        }
    }
    place_ellipsoid_tree(blocks, 11, top_y + 3, 8, 3, 3, 3, 10, 10, 25, 90, BlockId::CherryLeaves);
    set_blk(blocks, 10, top_y + 3, 10, BlockId::Chest);
    set_blk(blocks, 10, top_y + 2, 10, BlockId::EmeraldBlock);
    set_blk(blocks, 10, top_y + 3, 6, BlockId::Glowstone);
    set_blk(blocks, 7, top_y + 1, 6, BlockId::Torch);
}

pub(super) fn stamp_swamp_willow(blocks: &mut [u8], top_y: i32, seed: u32) {
    for x in 6..=9 {
        for z in 6..=9 {
            if hash_coords(x, z, seed.wrapping_add(9137)) % 2 == 0 {
                set_blk(blocks, x, top_y - 1, z, BlockId::Water);
                set_blk(blocks, x, top_y - 2, z, BlockId::Mud);
            }
        }
    }
    place_swamp_tree(blocks, 10, top_y, 7);
    for &(px, pz) in &[(4, 6), (4, 10), (7, 11)] {
        place_trunk(blocks, px, top_y + 1, pz, 3, BlockId::MossyCobblestone);
    }
    set_blk(blocks, 5, top_y, 9, BlockId::MossyCobblestone);
    set_blk(blocks, 5, top_y + 1, 9, BlockId::Chest);
    set_blk(blocks, 5, top_y - 1, 9, BlockId::EmeraldBlock);
    set_blk(blocks, 4, top_y + 4, 6, BlockId::Glowstone);
    set_blk(blocks, 6, top_y + 1, 10, BlockId::Torch);
}

pub(super) fn stamp_obsidian_spire(blocks: &mut [u8], top_y: i32, has_portal: bool, seed: u32) {
    place_sunken_lava_basin(blocks, 8, top_y + 1, 8, BlockId::BlackStone);
    if has_portal {
        stamp_ruined_portal(blocks, top_y + 1, seed);
    } else {
        for &(px, pz) in &[(5, 6), (11, 6), (5, 10), (11, 10)] {
            let h = 3 + (hash_coords(px, pz, seed.wrapping_add(1337)) % 3) as i32;
            place_trunk(blocks, px, top_y + 2, pz, h, BlockId::Obsidian);
        }
    }
    set_blk(blocks, 6, top_y + 2, 8, BlockId::Chest);
    set_blk(blocks, 6, top_y + 1, 8, BlockId::Obsidian);
    set_blk(blocks, 6, top_y, 8, BlockId::EmeraldBlock);
    set_blk(blocks, 7, top_y + 2, 6, BlockId::Glowstone);
}
