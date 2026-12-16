//! Operacje wokseli dla pędzli WorldEdit (`//br sphere`, `//br cyl`, `//br smooth`, `//br clipboard`).
//! Każde pociągnięcie pędzla przechodzi przez `run_chunk_batched_edit`, dając atomowe `//undo` i 1 wpis audytu.

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::{DimensionId, Schematic, SchematicRotation, CHUNK_SIZE_Y};

use super::super::core::ServerCore;
use super::brush_smooth::edit_smooth_terrain;
use super::history::PlayerClipboard;
use super::pattern::{BlockMask, BlockPattern};
use super::section_ops::{run_chunk_batched_edit, EditResult};

pub const MAX_BRUSH_RADIUS: i32 = 32;
pub const MAX_BRUSH_HEIGHT: i32 = 64;
pub const MAX_SMOOTH_RADIUS: i32 = 24;
pub const MAX_SMOOTH_ITERS: u8 = 8;

/// Kształt i parametry pędzla przypisanego do narzędzia gracza.
#[derive(Clone, Debug, PartialEq)]
pub enum BrushShape {
    Sphere {
        pattern: BlockPattern,
        radius: i32,
        hollow: bool,
    },
    Cylinder {
        pattern: BlockPattern,
        radius: i32,
        height: i32,
        hollow: bool,
    },
    Smooth {
        radius: i32,
        iterations: u8,
    },
    Clipboard {
        ignore_air: bool,
        center_y: bool,
    },
}

/// Pełne powiązanie pędzla z przedmiotem (`BrushShape` + opcjonalna maska lokalna `//mask`).
#[derive(Clone, Debug, PartialEq)]
pub struct BrushBinding {
    pub shape: BrushShape,
    pub mask: Option<BlockMask>,
}

impl BrushBinding {
    pub fn item_display_name(&self) -> String {
        match &self.shape {
            BrushShape::Sphere { radius, hollow, .. } => {
                format!("Brush: {}Sphere (r={radius})", if *hollow { "H" } else { "" })
            }
            BrushShape::Cylinder {
                radius,
                height,
                hollow,
                ..
            } => format!(
                "Brush: {}Cyl (r={radius}, h={height})",
                if *hollow { "H" } else { "" }
            ),
            BrushShape::Smooth { radius, iterations } => {
                format!("Brush: Smooth (r={radius}, x{iterations})")
            }
            BrushShape::Clipboard {
                ignore_air,
                center_y,
            } => format!(
                "Brush: Clipboard{}{}",
                if *ignore_air { " [-a]" } else { "" },
                if *center_y { " [-c]" } else { "" }
            ),
        }
    }

    pub fn item_lore(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(3);
        match &self.shape {
            BrushShape::Sphere { pattern, .. } | BrushShape::Cylinder { pattern, .. } => {
                lines.push(format!("Pattern: {}", pattern.describe()));
            }
            BrushShape::Smooth { radius, iterations } => {
                lines.push(format!("Gaussian smooth r={radius}, iter={iterations}"));
            }
            BrushShape::Clipboard {
                ignore_air,
                center_y,
            } => {
                lines.push(format!(
                    "Stamp clipboard (ignore_air={ignore_air}, center_y={center_y})"
                ));
            }
        }
        if let Some(m) = &self.mask {
            lines.push(format!("Mask: {}", m.describe()));
        }
        lines.push("Right-click: paint at crosshair".to_string());
        lines
    }
}

pub fn combine_masks(a: Option<&BlockMask>, b: Option<&BlockMask>) -> Option<BlockMask> {
    match (a, b) {
        (Some(ma), Some(mb)) => Some(ma.intersect(mb)),
        (Some(ma), None) => Some(ma.clone()),
        (None, Some(mb)) => Some(mb.clone()),
        (None, None) => None,
    }
}

/// Wykonuje pojedyncze uderzenie pędzla w punkt `target` z uwzględnieniem maski pędzla i `//gmask`.
pub fn apply_brush_stroke(
    core: &mut ServerCore,
    player_id: u32,
    dim: DimensionId,
    target: IVec3,
    binding: &BrushBinding,
    global_mask: Option<&BlockMask>,
) -> Result<EditResult, String> {
    let eff_mask = combine_masks(binding.mask.as_ref(), global_mask);
    match &binding.shape {
        BrushShape::Sphere {
            pattern,
            radius,
            hollow,
        } => edit_sphere_masked(
            core,
            Some(player_id),
            dim,
            target,
            (*radius).clamp(1, MAX_BRUSH_RADIUS),
            pattern,
            *hollow,
            eff_mask.as_ref(),
        ),
        BrushShape::Cylinder {
            pattern,
            radius,
            height,
            hollow,
        } => edit_cylinder_masked(
            core,
            Some(player_id),
            dim,
            target,
            (*radius).clamp(1, MAX_BRUSH_RADIUS),
            (*height).clamp(1, MAX_BRUSH_HEIGHT),
            pattern,
            *hollow,
            eff_mask.as_ref(),
            true,
        ),
        BrushShape::Smooth { radius, iterations } => edit_smooth_terrain(
            core,
            Some(player_id),
            dim,
            target,
            (*radius).clamp(1, MAX_SMOOTH_RADIUS),
            (*iterations).clamp(1, MAX_SMOOTH_ITERS),
            eff_mask.as_ref(),
        ),
        BrushShape::Clipboard {
            ignore_air,
            center_y,
        } => {
            let cb = core
                .edit_state
                .clipboards
                .get(&Some(player_id))
                .cloned()
                .ok_or_else(|| "Clipboard is empty. Use //copy or //schem load first.".to_string())?;
            edit_stamp_clipboard(
                core,
                Some(player_id),
                dim,
                target,
                &cb,
                *ignore_air,
                *center_y,
                eff_mask.as_ref(),
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn edit_sphere_masked(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    center: IVec3,
    radius: i32,
    pattern: &BlockPattern,
    hollow: bool,
    mask: Option<&BlockMask>,
) -> Result<EditResult, String> {
    let r = radius.clamp(1, 96);
    let min = IVec3::new(center.x - r, (center.y - r).max(0), center.z - r);
    let max = IVec3::new(
        center.x + r,
        (center.y + r).min(CHUNK_SIZE_Y - 1),
        center.z + r,
    );
    let r_sq = (r as f32 + 0.5) * (r as f32 + 0.5);
    let inner_r = (r as f32 - 0.5).max(0.0);
    let inner_sq = inner_r * inner_r;
    let seed = core.api.tick_counter ^ ((center.x as u64) << 21) ^ (center.z as u64);

    run_chunk_batched_edit(
        core,
        sender_id,
        dim,
        min,
        max,
        if hollow { "hsphere" } else { "sphere" },
        |cx, cz, blocks, mut fluid| {
            let lx0 = (min.x - (cx << 4)).clamp(0, 15);
            let lx1 = (max.x - (cx << 4)).clamp(0, 15);
            let lz0 = (min.z - (cz << 4)).clamp(0, 15);
            let lz1 = (max.z - (cz << 4)).clamp(0, 15);
            let mut changed = 0u64;
            for lx in lx0..=lx1 {
                let wx = (cx << 4) + lx;
                let dx = (wx - center.x) as f32;
                let dx2 = dx * dx;
                let x_base = (lx as usize) << 11;
                for y in min.y..=max.y {
                    let dy = (y - center.y) as f32;
                    let dxy2 = dx2 + dy * dy;
                    if dxy2 > r_sq {
                        continue;
                    }
                    let row = x_base | ((y as usize) << 4);
                    for lz in lz0..=lz1 {
                        let wz = (cz << 4) + lz;
                        let dz = (wz - center.z) as f32;
                        let d2 = dxy2 + dz * dz;
                        if d2 <= r_sq && (!hollow || d2 >= inner_sq) {
                            let idx = row | (lz as usize);
                            let cur = blocks[idx];
                            if mask.is_some_and(|m| !m.matches_u8(cur)) {
                                continue;
                            }
                            let target = pattern.sample(wx, y, wz, seed).to_u8();
                            if cur != target {
                                blocks[idx] = target;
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

#[allow(clippy::too_many_arguments)]
pub fn edit_cylinder_masked(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    center: IVec3,
    radius: i32,
    height: i32,
    pattern: &BlockPattern,
    hollow: bool,
    mask: Option<&BlockMask>,
    center_vertically: bool,
) -> Result<EditResult, String> {
    let r = radius.clamp(1, 96);
    let h = height.clamp(1, CHUNK_SIZE_Y);
    let y_start = if center_vertically {
        center.y - h / 2
    } else {
        center.y
    };
    let min = IVec3::new(center.x - r, y_start.clamp(0, CHUNK_SIZE_Y - 1), center.z - r);
    let max = IVec3::new(
        center.x + r,
        (y_start + h - 1).clamp(0, CHUNK_SIZE_Y - 1),
        center.z + r,
    );
    let r_sq = (r as f32 + 0.5) * (r as f32 + 0.5);
    let inner_r = (r as f32 - 0.5).max(0.0);
    let inner_sq = inner_r * inner_r;
    let seed = core.api.tick_counter ^ ((center.x as u64) << 21) ^ (center.z as u64);

    run_chunk_batched_edit(
        core,
        sender_id,
        dim,
        min,
        max,
        if hollow { "hcyl" } else { "cyl" },
        |cx, cz, blocks, mut fluid| {
            let lx0 = (min.x - (cx << 4)).clamp(0, 15);
            let lx1 = (max.x - (cx << 4)).clamp(0, 15);
            let lz0 = (min.z - (cz << 4)).clamp(0, 15);
            let lz1 = (max.z - (cz << 4)).clamp(0, 15);
            let mut changed = 0u64;
            for lx in lx0..=lx1 {
                let wx = (cx << 4) + lx;
                let dx = (wx - center.x) as f32;
                let dx2 = dx * dx;
                let x_base = (lx as usize) << 11;
                for lz in lz0..=lz1 {
                    let wz = (cz << 4) + lz;
                    let dz = (wz - center.z) as f32;
                    let d2 = dx2 + dz * dz;
                    if d2 <= r_sq && (!hollow || d2 >= inner_sq) {
                        for y in min.y..=max.y {
                            let idx = x_base | ((y as usize) << 4) | (lz as usize);
                            let cur = blocks[idx];
                            if mask.is_some_and(|m| !m.matches_u8(cur)) {
                                continue;
                            }
                            let target = pattern.sample(wx, y, wz, seed).to_u8();
                            if cur != target {
                                blocks[idx] = target;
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

/// Stempluje zawartość schowka gracza (`//br clipboard`) z zachowaniem rotacji, maski oraz pełnego `//undo`.
#[allow(clippy::too_many_arguments)]
pub fn edit_stamp_clipboard(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    target: IVec3,
    cb: &PlayerClipboard,
    ignore_air: bool,
    center_y: bool,
    mask: Option<&BlockMask>,
) -> Result<EditResult, String> {
    let schem = &cb.schematic;
    let sw = schem.width as i32;
    let sh = schem.height as i32;
    let sd = schem.depth as i32;
    if sw <= 0 || sh <= 0 || sd <= 0 {
        return Ok(EditResult::default());
    }
    let (rw, rd) = cb.rotation.rotated_dims(sw, sd);
    let base_y = if center_y {
        target.y - sh / 2
    } else {
        target.y + 1
    };
    let origin = IVec3::new(target.x - rw / 2, base_y, target.z - rd / 2);
    let raw_max = IVec3::new(origin.x + rw - 1, origin.y + sh - 1, origin.z + rd - 1);
    if raw_max.y < 0 || origin.y >= CHUNK_SIZE_Y {
        return Ok(EditResult::default());
    }
    let min = IVec3::new(origin.x, origin.y.max(0), origin.z);
    let max = IVec3::new(raw_max.x, raw_max.y.min(CHUNK_SIZE_Y - 1), raw_max.z);
    let palette_u8: Vec<u8> = schem
        .palette
        .iter()
        .map(|name| Schematic::resolve_block_name(name).to_u8())
        .collect();
    let inv_rot = match cb.rotation {
        SchematicRotation::Deg0 => SchematicRotation::Deg0,
        SchematicRotation::Deg90 => SchematicRotation::Deg270,
        SchematicRotation::Deg180 => SchematicRotation::Deg180,
        SchematicRotation::Deg270 => SchematicRotation::Deg90,
    };

    run_chunk_batched_edit(
        core,
        sender_id,
        dim,
        min,
        max,
        "clipboard",
        |cx, cz, blocks, mut fluid| {
            let lx0 = (min.x - (cx << 4)).clamp(0, 15);
            let lx1 = (max.x - (cx << 4)).clamp(0, 15);
            let lz0 = (min.z - (cz << 4)).clamp(0, 15);
            let lz1 = (max.z - (cz << 4)).clamp(0, 15);
            let mut changed = 0u64;
            for lx in lx0..=lx1 {
                let wx = (cx << 4) + lx;
                let rx = wx - origin.x;
                let x_base = (lx as usize) << 11;
                for lz in lz0..=lz1 {
                    let wz = (cz << 4) + lz;
                    let rz = wz - origin.z;
                    let (sx, sz) = inv_rot.transform_local(rx, rz, rw, rd);
                    if sx < 0 || sx >= sw || sz < 0 || sz >= sd {
                        continue;
                    }
                    for y in min.y..=max.y {
                        let sy = y - origin.y;
                        if sy < 0 || sy >= sh {
                            continue;
                        }
                        let s_idx = schem.index(sx as usize, sy as usize, sz as usize);
                        let pal_idx = schem.blocks.get(s_idx).copied().unwrap_or(0) as usize;
                        let target_u8 = palette_u8.get(pal_idx).copied().unwrap_or(0);
                        if ignore_air && target_u8 == BlockId::Air.to_u8() {
                            continue;
                        }
                        let idx = x_base | ((y as usize) << 4) | (lz as usize);
                        if mask.is_some_and(|m| !m.matches_u8(blocks[idx])) {
                            continue;
                        }
                        if blocks[idx] != target_u8 {
                            blocks[idx] = target_u8;
                            if let Some(fm) = fluid.as_deref_mut() {
                                fm[idx] = schem
                                    .fluid_meta
                                    .as_ref()
                                    .and_then(|v| v.get(s_idx).copied())
                                    .unwrap_or(0);
                            }
                            changed += 1;
                        }
                    }
                }
            }
            changed
        },
    )
}
