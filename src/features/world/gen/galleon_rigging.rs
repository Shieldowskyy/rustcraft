//! Upper deck superstructures and 3-mast rigging for the 3x1 ocean Grand Galleon.
//! Stamps the Forecastle, bowsprit & anchor chain, Captain's Cabin, Quarterdeck, and billowing sails.

use crate::features::blocks::{BlockId, STAIR_FACING_EAST, STAIR_FACING_WEST};

use super::galleon::{hull_half_width, GalleonPalette, GalleonStamp};

pub(super) fn place_forecastle_and_bowsprit(s: &mut GalleonStamp<'_>, p: &GalleonPalette) {
    let sy = s.sea_y;
    let cz = 8;

    // Raised Forecastle deck (`gx = 9..=15`, floor at `sy + 4`)
    for gx in 9..=15 {
        let Some(hw) = hull_half_width(gx) else { continue };
        for dz in -hw..=hw {
            let gz = cz + dz;
            let edge = dz.abs() == hw || gx == 9 || gx == 15;
            s.set(gx, sy + 3, gz, if edge { p.hull } else { BlockId::Air });
            s.set(gx, sy + 4, gz, if edge { p.rib } else { p.deck });
            if edge && !(gx == 15 && (7..=9).contains(&gz)) {
                s.set(gx, sy + 5, gz, p.hull);
            }
        }
    }
    // Forecastle torches & stairs ascending West (`-X`) from Main Deck (`sy + 2`) to Forecastle (`sy + 4`)
    s.set(11, sy + 6, 6, BlockId::Torch);
    s.set(11, sy + 6, 10, BlockId::Torch);
    for gz in 7..=9 {
        s.set_meta(17, sy + 3, gz, p.stairs, STAIR_FACING_WEST);
        s.set(16, sy + 3, gz, p.hull);
        s.set_meta(16, sy + 4, gz, p.stairs, STAIR_FACING_WEST);
    }

    // Golden figurehead + angled bowsprit (`gx = 1..=7`) + jib sail + hanging IronBars anchor chain
    s.set(6, sy + 3, cz, p.trim);
    for step in 0..=6 {
        let bx = 7 - step;
        let by = sy + 4 + (step / 2);
        s.set(bx, by, cz, p.rib);
        if (1..=5).contains(&step) {
            s.set(bx, by + 1, cz, p.sail_main);
            if step >= 2 {
                s.set(bx, by + 2, cz, p.sail_main);
            }
        }
    }
    // IronBars anchor chain dropping outside starboard bow (`gz = 11`, outside hull `hw = 2`) into the sea
    for y in (sy - 4)..=(sy + 3) {
        s.set(9, y, 11, BlockId::IronBars);
    }
}

pub(super) fn place_quarterdeck_and_cabin(s: &mut GalleonStamp<'_>, p: &GalleonPalette) {
    let sy = s.sea_y;
    let cz = 8;

    // Grand Captain's Cabin (`gx = 34..=43`, interior `sy + 3..=sy + 5`, Quarterdeck roof at `sy + 6`)
    for gx in 34..=43 {
        let Some(hw) = hull_half_width(gx) else { continue };
        for dz in -hw..=hw {
            let gz = cz + dz;
            let edge = dz.abs() == hw || gx == 34 || gx == 43;
            for dy in 3..=5 {
                if edge {
                    s.set(gx, sy + dy, gz, if dy == 5 { p.rib } else { p.hull });
                } else {
                    s.set(gx, sy + dy, gz, BlockId::Air);
                }
            }
            s.set(gx, sy + 6, gz, if edge { p.rib } else { p.deck });
            // Quarterdeck parapet rail (leave `gz = 4, 12` open at `gx = 34` for side stairs)
            if edge && !(gx == 34 && (gz == 4 || gz == 12)) {
                s.set(gx, sy + 7, gz, p.hull);
            }
        }
    }

    // Framed double doors entering the Captain's Cabin (`gx = 34`, solid jambs at `gz = 6, 9`, lintel at `sy + 5`)
    s.set(34, sy + 3, 7, BlockId::Door);
    s.set(34, sy + 4, 7, BlockId::Door);
    s.set(34, sy + 3, 8, BlockId::Door);
    s.set(34, sy + 4, 8, BlockId::Door);

    // Panoramic stern gallery windows & cabin side windows
    for gz in 6..=10 {
        s.set(43, sy + 4, gz, BlockId::Glass);
    }
    for &gx in &[37, 40] {
        if let Some(hw) = hull_half_width(gx) {
            s.set(gx, sy + 4, cz - hw, BlockId::Glass);
            s.set(gx, sy + 4, cz + hw, BlockId::Glass);
        }
    }

    // Captain's Cabin furnishings & flagship treasure
    s.set(36, sy + 3, 4, BlockId::Bookshelf);
    s.set(37, sy + 3, 4, BlockId::Bookshelf);
    s.set(38, sy + 3, 4, BlockId::CraftingTable);
    s.set(39, sy + 3, 4, BlockId::Furnace);
    s.set(37, sy + 3, 12, BlockId::Bed);
    s.set(38, sy + 3, 12, BlockId::Bed);
    s.set(41, sy + 3, 6, BlockId::Chest);
    s.set(41, sy + 3, 10, BlockId::Chest);
    s.set(41, sy + 3, 8, p.trim);
    s.set(38, sy + 5, 8, BlockId::Torch);
    s.set(41, sy + 5, 8, BlockId::Torch);

    // Twin side staircases ascending East (`+X`) from Main Deck (`sy + 2`) to Quarterdeck (`sy + 6`)
    for &gz in &[4, 12] {
        for step in 0..4 {
            let sx = 30 + step;
            let step_y = sy + 3 + step;
            if step > 0 {
                s.fill(sx, sx, sy + 3, step_y - 1, gz, gz, p.hull);
            }
            s.set_meta(sx, step_y, gz, p.stairs, STAIR_FACING_EAST);
        }
    }

    // Quarterdeck helm podium, wheel, & glowing stern lanterns
    s.set(39, sy + 7, cz, p.rib);
    s.set(39, sy + 8, cz, BlockId::IronBars);
    s.set(43, sy + 8, 5, BlockId::Glowstone);
    s.set(43, sy + 8, 11, BlockId::Glowstone);
}

pub(super) fn place_masts_and_sails(s: &mut GalleonStamp<'_>, p: &GalleonPalette) {
    let sy = s.sea_y;
    let cz = 8;

    // 1. Foremast (`gx = 13`, `sy + 5 ..= sy + 19`)
    s.fill(13, 13, sy + 5, sy + 19, cz, cz, p.rib);
    stamp_billowing_sail(s, p, 13, sy + 8, sy + 15, 4);
    s.fill(14, 16, sy + 19, sy + 19, cz, cz, p.banner);

    // 2. Towering Main Mast (`gx = 23`, stepped down to keel `sy - 4 ..= sy + 25`)
    s.fill(23, 23, sy - 4, sy + 25, cz, cz, p.rib);
    stamp_billowing_sail(s, p, 23, sy + 6, sy + 12, 6);
    stamp_billowing_sail(s, p, 23, sy + 14, sy + 19, 4);
    // Wooden Crow's Nest at `sy + 21` + ladder climbing from Main Deck
    s.fill(22, 24, sy + 21, sy + 21, cz - 1, cz + 1, p.deck);
    s.set(22, sy + 22, cz - 1, p.hull);
    s.set(22, sy + 22, cz + 1, p.hull);
    s.set(24, sy + 22, cz - 1, p.hull);
    s.set(24, sy + 22, cz + 1, p.hull);
    s.set(22, sy + 22, cz, BlockId::Torch);
    s.set(24, sy + 21, cz, BlockId::Air);
    for y in (sy + 3)..=(sy + 21) {
        s.set(24, y, cz, BlockId::Ladder);
    }
    // Streaming flagship pennant at masthead
    s.fill(24, 27, sy + 25, sy + 25, cz, cz, p.banner);
    s.fill(25, 26, sy + 24, sy + 24, cz, cz, p.banner);
    // IronBars shrouds / rigging along port & starboard of Main Mast
    for dy in 4..=12 {
        s.set(23, sy + dy, 2 + (dy - 4) / 2, BlockId::IronBars);
        s.set(23, sy + dy, 14 - (dy - 4) / 2, BlockId::IronBars);
    }

    // 3. Rear Mizzen Mast (`gx = 36`, `sy + 7 ..= sy + 20`)
    s.fill(36, 36, sy + 7, sy + 20, cz, cz, p.rib);
    stamp_billowing_sail(s, p, 36, sy + 10, sy + 16, 4);
    s.fill(37, 39, sy + 20, sy + 20, cz, cz, p.banner);
}

fn stamp_billowing_sail(
    s: &mut GalleonStamp<'_>,
    p: &GalleonPalette,
    mast_x: i32,
    y_bot: i32,
    y_top: i32,
    half_w: i32,
) {
    let cz = 8;
    // Upper and lower wooden yardarms
    s.fill(mast_x, mast_x, y_top + 1, y_top + 1, cz - half_w, cz + half_w, p.rib);
    s.fill(mast_x, mast_x, y_bot, y_bot, cz - half_w, cz + half_w, p.rib);
    // Billowing curved wool sail belly puffing forward (`-X`) in the wind
    for y in y_bot..=y_top {
        let mid_y = (y_bot + y_top) / 2;
        let puff = if (y - mid_y).abs() <= 1 { 2 } else { 1 };
        let wool = if (y - y_bot) % 3 == 1 { p.sail_stripe } else { p.sail_main };
        for dz in -half_w..=half_w {
            let edge_pull = if dz.abs() == half_w { 1 } else { 0 };
            let sx = mast_x - (puff - edge_pull).max(1);
            s.set(sx, y, cz + dz, wool);
        }
    }
}
