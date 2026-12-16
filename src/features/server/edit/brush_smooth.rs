//! Wygładzanie rzeźby terenu filtrem Gaussa 3×3 na lokalnej mapie wysokości (`//br smooth [r] [iter]`).
//! Działa wyłącznie na odsłoniętych powierzchniach i zachowuje warstwę darni (`Grass` nad `Dirt`).

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::{DimensionId, CHUNK_SIZE_Y};

use super::super::core::ServerCore;
use super::brush_ops::{MAX_SMOOTH_ITERS, MAX_SMOOTH_RADIUS};
use super::pattern::BlockMask;
use super::section_ops::{run_chunk_batched_edit, EditResult};

/// Wygładza mapę wysokości terenu wokół `center` filtrem Gaussa 3×3 (`iterations` przebiegów).
pub fn edit_smooth_terrain(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    center: IVec3,
    radius: i32,
    iterations: u8,
    mask: Option<&BlockMask>,
) -> Result<EditResult, String> {
    let r = radius.clamp(1, MAX_SMOOTH_RADIUS);
    let iters = iterations.clamp(1, MAX_SMOOTH_ITERS);
    let margin = (iters as i32).min(4) + 1;
    let gx0 = center.x - r - margin;
    let gx1 = center.x + r + margin;
    let gz0 = center.z - r - margin;
    let gz1 = center.z + r + margin;
    let gw = (gx1 - gx0 + 1) as usize;
    let gd = (gz1 - gz0 + 1) as usize;
    let y_bot = (center.y - r - 8).max(1);
    let y_top = (center.y + r + 10).min(CHUNK_SIZE_Y - 1);

    let mut orig_h = vec![None::<i32>; gw * gd];
    let mut top_blk = vec![BlockId::Stone; gw * gd];
    let mut under_blk = vec![BlockId::Dirt; gw * gd];

    for gz in 0..gd {
        let wz = gz0 + gz as i32;
        for gx in 0..gw {
            let wx = gx0 + gx as i32;
            let _ = core.world.ensure_chunk_sync(dim, wx >> 4, wz >> 4);
            let above_top = if y_top + 1 < CHUNK_SIZE_Y {
                core.world.get_block(dim, IVec3::new(wx, y_top + 1, wz))
            } else {
                BlockId::Air
            };
            let mut prev_above_solid = above_top.is_solid();
            for y in (y_bot..=y_top).rev() {
                let b = core.world.get_block(dim, IVec3::new(wx, y, wz));
                let solid = b.is_solid();
                if solid && !prev_above_solid {
                    let cell = gz * gw + gx;
                    orig_h[cell] = Some(y);
                    top_blk[cell] = b;
                    under_blk[cell] = if b == BlockId::Grass {
                        BlockId::Dirt
                    } else if y > 0 {
                        let below = core.world.get_block(dim, IVec3::new(wx, y - 1, wz));
                        if below.is_solid() { below } else { b }
                    } else {
                        b
                    };
                    break;
                }
                prev_above_solid = solid;
            }
        }
    }

    let mut cur: Vec<Option<f32>> = orig_h.iter().map(|h| h.map(|v| v as f32)).collect();
    let mut next = cur.clone();
    const KERNEL: [[f32; 3]; 3] = [[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]];
    for _ in 0..iters {
        for gz in 0..gd {
            for gx in 0..gw {
                let cell = gz * gw + gx;
                if cur[cell].is_none() {
                    next[cell] = None;
                    continue;
                }
                let mut sum = 0.0f32;
                let mut wsum = 0.0f32;
                for (kz, dz) in (-1i32..=1).enumerate() {
                    let nz = gz as i32 + dz;
                    if nz < 0 || nz >= gd as i32 {
                        continue;
                    }
                    for (kx, dx) in (-1i32..=1).enumerate() {
                        let nx = gx as i32 + dx;
                        if nx < 0 || nx >= gw as i32 {
                            continue;
                        }
                        if let Some(nh) = cur[nz as usize * gw + nx as usize] {
                            let w = KERNEL[kz][kx];
                            sum += nh * w;
                            wsum += w;
                        }
                    }
                }
                next[cell] = (wsum > 0.0).then(|| sum / wsum);
            }
        }
        std::mem::swap(&mut cur, &mut next);
    }

    let r_sq = (r as f32 + 0.5) * (r as f32 + 0.5);
    let mut target_h = vec![None::<i32>; gw * gd];
    let mut edit_min_y = CHUNK_SIZE_Y - 1;
    let mut edit_max_y = 0i32;
    let mut any_diff = false;
    for gz in 0..gd {
        let wz = gz0 + gz as i32;
        let dz = (wz - center.z) as f32;
        for gx in 0..gw {
            let wx = gx0 + gx as i32;
            let dx = (wx - center.x) as f32;
            if dx * dx + dz * dz > r_sq {
                continue;
            }
            let cell = gz * gw + gx;
            if let (Some(oh), Some(sh)) = (orig_h[cell], cur[cell]) {
                let nh = (sh.round() as i32).clamp(y_bot, y_top);
                if nh != oh {
                    target_h[cell] = Some(nh);
                    edit_min_y = edit_min_y.min(oh.min(nh));
                    edit_max_y = edit_max_y.max(oh.max(nh));
                    any_diff = true;
                }
            }
        }
    }
    if !any_diff {
        return Ok(EditResult::default());
    }

    let min = IVec3::new(center.x - r, edit_min_y, center.z - r);
    let max = IVec3::new(center.x + r, edit_max_y, center.z + r);
    run_chunk_batched_edit(
        core,
        sender_id,
        dim,
        min,
        max,
        "smooth",
        |cx, cz, blocks, mut fluid| {
            let lx0 = (min.x - (cx << 4)).clamp(0, 15);
            let lx1 = (max.x - (cx << 4)).clamp(0, 15);
            let lz0 = (min.z - (cz << 4)).clamp(0, 15);
            let lz1 = (max.z - (cz << 4)).clamp(0, 15);
            let mut changed = 0u64;
            for lx in lx0..=lx1 {
                let wx = (cx << 4) + lx;
                let gx = (wx - gx0) as usize;
                let x_base = (lx as usize) << 11;
                for lz in lz0..=lz1 {
                    let wz = (cz << 4) + lz;
                    let gz = (wz - gz0) as usize;
                    let cell = gz * gw + gx;
                    let (Some(oh), Some(nh)) = (orig_h[cell], target_h[cell]) else {
                        continue;
                    };
                    let top_u8 = top_blk[cell].to_u8();
                    let under_u8 = under_blk[cell].to_u8();
                    if nh < oh {
                        for y in (nh + 1)..=oh {
                            let idx = x_base | ((y as usize) << 4) | (lz as usize);
                            if mask.is_some_and(|m| !m.matches_u8(blocks[idx])) {
                                continue;
                            }
                            if blocks[idx] != BlockId::Air.to_u8() {
                                blocks[idx] = BlockId::Air.to_u8();
                                if let Some(fm) = fluid.as_deref_mut() {
                                    fm[idx] = 0;
                                }
                                changed += 1;
                            }
                        }
                        let surf_idx = x_base | ((nh as usize) << 4) | (lz as usize);
                        if blocks[surf_idx] != top_u8
                            && !mask.is_some_and(|m| !m.matches_u8(blocks[surf_idx]))
                        {
                            blocks[surf_idx] = top_u8;
                            changed += 1;
                        }
                    } else if nh > oh {
                        if top_blk[cell] == BlockId::Grass {
                            let old_idx = x_base | ((oh as usize) << 4) | (lz as usize);
                            if blocks[old_idx] == BlockId::Grass.to_u8()
                                && !mask.is_some_and(|m| !m.matches_u8(blocks[old_idx]))
                            {
                                blocks[old_idx] = under_u8;
                                changed += 1;
                            }
                        }
                        for y in (oh + 1)..=nh {
                            let idx = x_base | ((y as usize) << 4) | (lz as usize);
                            if mask.is_some_and(|m| !m.matches_u8(blocks[idx])) {
                                continue;
                            }
                            let desired = if y == nh { top_u8 } else { under_u8 };
                            if blocks[idx] != desired {
                                blocks[idx] = desired;
                                if let Some(fm) = fluid.as_deref_mut() {
                                    fm[idx] = 0;
                                }
                                changed += 1;
                            }
                        }
                    }
                }
            }
            changed
        },
    )
}
