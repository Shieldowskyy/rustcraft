//! Szybki silnik masowych edycji WorldEdit operujący bezpośrednio na ciągłych wycinkach chunków `16x128x16`.
//! Jedno unieważnienie cache/replikacji per chunk, skompresowany snapshot `//undo` i jeden wpis `BulkOpRecord` w audycie.

use std::sync::Arc;

use crate::core::coords::WorldPos;
use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::region_file::ChunkFlags;
use crate::features::world::{DimensionId, CHUNK_SIZE_Y};

use super::super::audit::current_unix_secs;
use super::super::block_change::{BlockActor, BulkBlockChange, ChangeCause};
use super::super::core::ServerCore;
use super::history::{CompressedChunkSnapshot, EditHistoryEntry};

pub const MAX_EDIT_VOLUME: u64 = 16_000_000;

/// Wynik operacji WorldEdit (liczba zmienionych bloków, dotkniętych chunków oraz ID operacji).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditResult {
    pub op_id: u64,
    pub changed_blocks: u64,
    pub chunks_touched: usize,
}

/// Rozpoznaje nazwę bloku (bez względu na wielkość liter i podkreślenia, np. `stone`, `diamond_block`, `air`).
pub fn parse_block_name(raw: &str) -> Option<BlockId> {
    let needle = raw.trim().to_ascii_lowercase().replace(['_', ' '], "");
    for id in 0..=255u8 {
        let b = BlockId::from_u8(id);
        if format!("{b:?}").to_ascii_lowercase() == needle {
            return Some(b);
        }
    }
    None
}

fn clamp_bounds(a: IVec3, b: IVec3) -> (IVec3, IVec3) {
    let min = IVec3::new(
        a.x.min(b.x),
        a.y.min(b.y).clamp(0, CHUNK_SIZE_Y - 1),
        a.z.min(b.z),
    );
    let max = IVec3::new(
        a.x.max(b.x),
        a.y.max(b.y).clamp(0, CHUNK_SIZE_Y - 1),
        a.z.max(b.z),
    );
    (min, max)
}

fn box_volume(min: IVec3, max: IVec3) -> u64 {
    let dx = (max.x as i64 - min.x as i64 + 1).max(0) as u64;
    let dy = (max.y as i64 - min.y as i64 + 1).max(0) as u64;
    let dz = (max.z as i64 - min.z as i64 + 1).max(0) as u64;
    dx.saturating_mul(dy).saturating_mul(dz)
}

/// Wspólny wykonawca operacji chunk-po-chunku: snapshot `undo`, mutacja bufora, jedno odświeżenie sieci i 1 wpis audytu.
pub fn run_chunk_batched_edit<F>(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    raw_a: IVec3,
    raw_b: IVec3,
    label: &str,
    mut mutate_chunk: F,
) -> Result<EditResult, String>
where
    F: FnMut(i32, i32, &mut [u8], Option<&mut [u8]>) -> u64,
{
    let (min, max) = clamp_bounds(raw_a, raw_b);
    let vol = box_volume(min, max);
    if vol > MAX_EDIT_VOLUME {
        return Err(format!(
            "Selection volume ({vol}) exceeds server WorldEdit limit ({MAX_EDIT_VOLUME})."
        ));
    }

    let op_id = core.block_changes.alloc_op_id();
    let tick = core.api.tick_counter;
    let min_cx = min.x >> 4;
    let max_cx = max.x >> 4;
    let min_cz = min.z >> 4;
    let max_cz = max.z >> 4;

    let mut snapshots = Vec::new();
    let mut changed_total = 0u64;

    for cx in min_cx..=max_cx {
        for cz in min_cz..=max_cz {
            let sc = core.world.ensure_chunk_sync(dim, cx, cz);
            let before_snap = CompressedChunkSnapshot::capture(dim, cx, cz, &sc.chunk.blocks)?;
            let blocks = Arc::make_mut(&mut sc.chunk.blocks);
            let fluid_opt = sc.chunk.fluid_meta.as_mut().map(Arc::make_mut);
            let changed = mutate_chunk(
                cx,
                cz,
                blocks.as_mut_slice(),
                fluid_opt.map(Vec::as_mut_slice),
            );
            if changed > 0 {
                sc.chunk.dirty = true;
                sc.chunk.urgent_dirty = true;
                sc.chunk.edit_seq = sc.chunk.edit_seq.wrapping_add(1);
                sc.dirty_disk = true;
                sc.compressed_cache = None;
                sc.compress_pending = false;
                sc.edit_seq = sc.edit_seq.wrapping_add(1);
                sc.meta.last_player_edit_tick = tick.max(1);
                sc.meta.player_edit_count = sc
                    .meta
                    .player_edit_count
                    .saturating_add(changed.min(u32::MAX as u64) as u32);
                sc.meta
                    .flags
                    .insert(ChunkFlags::PLAYER_EDITED);
                sc.meta
                    .flags
                    .insert(ChunkFlags::SCHEMATIC_PASTED);
                snapshots.push(before_snap);
                changed_total = changed_total.saturating_add(changed);
            }
        }
    }

    let chunks_touched = snapshots.len();
    if changed_total > 0 {
        let actor = sender_id.map_or(BlockActor::Console, BlockActor::Player);
        let actor_id = core.resolve_block_actor(actor);
        let actor_label = core.block_changes.actor_name(actor_id).to_string();
        let bulk = BulkBlockChange {
            op_id,
            world_id: u16::from(dim.to_u8()),
            dim,
            min: WorldPos(min),
            max: WorldPos(max),
            block_count: changed_total,
            actor,
            actor_id,
            cause: ChangeCause::Edit(op_id),
            tick,
        };
        core.block_changes.emit_bulk(bulk);
        core.audit
            .record_bulk_op(&bulk, &actor_label, current_unix_secs());
        core.edit_state.push_undo(
            sender_id,
            EditHistoryEntry {
                op_id,
                label: label.to_string(),
                chunks: snapshots,
            },
        );
        core.invalidate_world_chunks_for_players(
            u16::from(dim.to_u8()),
            dim,
            min.x..=max.x,
            min.z..=max.z,
        );
    }

    Ok(EditResult {
        op_id,
        changed_blocks: changed_total,
        chunks_touched,
    })
}

/// Wypełnia zaznaczony prostopadłościan blokiem `block` za pomocą ciągłych operacji `slice::fill` (`memset`).
pub fn edit_set(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    a: IVec3,
    b: IVec3,
    block: BlockId,
) -> Result<EditResult, String> {
    let (min, max) = clamp_bounds(a, b);
    let target = block.to_u8();
    // DLACZEGO: Układ tablicy bloku w chunku to `((lx << 11) | (y << 4) | lz)`, więc oś `Z` jest
    // ciągła w pamięci (`16` bajtów). Wypełnianie całych pasm `z0..=z1` przez `fill()` osiąga przepustowość `memset`.
    run_chunk_batched_edit(core, sender_id, dim, min, max, "set", |cx, cz, blocks, mut fluid| {
        let lx0 = (min.x - (cx << 4)).clamp(0, 15) as usize;
        let lx1 = (max.x - (cx << 4)).clamp(0, 15) as usize;
        let lz0 = (min.z - (cz << 4)).clamp(0, 15) as usize;
        let lz1 = (max.z - (cz << 4)).clamp(0, 15) as usize;
        let y0 = min.y as usize;
        let y1 = max.y as usize;
        let strip_len = (lz1 - lz0 + 1) as u64;
        let mut changed = 0u64;
        for lx in lx0..=lx1 {
            let x_base = lx << 11;
            for y in y0..=y1 {
                let start = x_base | (y << 4) | lz0;
                let end = start + (lz1 - lz0 + 1);
                blocks[start..end].fill(target);
                if let Some(fm) = fluid.as_deref_mut() {
                    fm[start..end].fill(0);
                }
                changed += strip_len;
            }
        }
        changed
    })
}

/// Podmienia w zaznaczeniu wszystkie bloki `from` na `to` bezpośrednio na wycinkach chunków.
pub fn edit_replace(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    a: IVec3,
    b: IVec3,
    from: BlockId,
    to: BlockId,
) -> Result<EditResult, String> {
    let (min, max) = clamp_bounds(a, b);
    let from_u8 = from.to_u8();
    let to_u8 = to.to_u8();
    run_chunk_batched_edit(
        core,
        sender_id,
        dim,
        min,
        max,
        "replace",
        |cx, cz, blocks, mut fluid| {
            let lx0 = (min.x - (cx << 4)).clamp(0, 15) as usize;
            let lx1 = (max.x - (cx << 4)).clamp(0, 15) as usize;
            let lz0 = (min.z - (cz << 4)).clamp(0, 15) as usize;
            let lz1 = (max.z - (cz << 4)).clamp(0, 15) as usize;
            let y0 = min.y as usize;
            let y1 = max.y as usize;
            let mut changed = 0u64;
            for lx in lx0..=lx1 {
                let x_base = lx << 11;
                for y in y0..=y1 {
                    let row_base = x_base | (y << 4);
                    for lz in lz0..=lz1 {
                        let idx = row_base | lz;
                        if blocks[idx] == from_u8 {
                            blocks[idx] = to_u8;
                            if let Some(fm) = fluid.as_deref_mut() {
                                fm[idx] = 0;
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

/// Buduje 4 pionowe ściany obwodowe zaznaczenia (`//walls`).
pub fn edit_walls(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    a: IVec3,
    b: IVec3,
    block: BlockId,
) -> Result<EditResult, String> {
    let (min, max) = clamp_bounds(a, b);
    let target = block.to_u8();
    run_chunk_batched_edit(
        core,
        sender_id,
        dim,
        min,
        max,
        "walls",
        |cx, cz, blocks, mut fluid| {
            let lx0 = (min.x - (cx << 4)).clamp(0, 15);
            let lx1 = (max.x - (cx << 4)).clamp(0, 15);
            let lz0 = (min.z - (cz << 4)).clamp(0, 15);
            let lz1 = (max.z - (cz << 4)).clamp(0, 15);
            let mut changed = 0u64;
            for lx in lx0..=lx1 {
                let wx = (cx << 4) + lx;
                let x_edge = wx == min.x || wx == max.x;
                let x_base = (lx as usize) << 11;
                for lz in lz0..=lz1 {
                    let wz = (cz << 4) + lz;
                    if !x_edge && wz != min.z && wz != max.z {
                        continue;
                    }
                    for y in min.y..=max.y {
                        let idx = x_base | ((y as usize) << 4) | (lz as usize);
                        if blocks[idx] != target {
                            blocks[idx] = target;
                            if let Some(fm) = fluid.as_deref_mut() {
                                fm[idx] = 0;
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

/// Generuje pełną (`hollow = false`) lub pustą (`hollow = true`) sferę o promieniu `radius`.
pub fn edit_sphere(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    center: IVec3,
    radius: i32,
    block: BlockId,
    hollow: bool,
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
    let target = block.to_u8();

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
                let dx = ((cx << 4) + lx - center.x) as f32;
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
                        let dz = ((cz << 4) + lz - center.z) as f32;
                        let d2 = dxy2 + dz * dz;
                        if d2 <= r_sq && (!hollow || d2 >= inner_sq) {
                            let idx = row | (lz as usize);
                            if blocks[idx] != target {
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

/// Generuje walec pełny (`hollow = false`) lub pusty (`hollow = true`).
pub fn edit_cylinder(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    base_center: IVec3,
    radius: i32,
    height: i32,
    block: BlockId,
    hollow: bool,
) -> Result<EditResult, String> {
    let r = radius.clamp(1, 96);
    let h = height.clamp(1, CHUNK_SIZE_Y);
    let min = IVec3::new(base_center.x - r, base_center.y.max(0), base_center.z - r);
    let max = IVec3::new(
        base_center.x + r,
        (base_center.y + h - 1).min(CHUNK_SIZE_Y - 1),
        base_center.z + r,
    );
    let r_sq = (r as f32 + 0.5) * (r as f32 + 0.5);
    let inner_r = (r as f32 - 0.5).max(0.0);
    let inner_sq = inner_r * inner_r;
    let target = block.to_u8();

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
                let dx = ((cx << 4) + lx - base_center.x) as f32;
                let dx2 = dx * dx;
                let x_base = (lx as usize) << 11;
                for lz in lz0..=lz1 {
                    let dz = ((cz << 4) + lz - base_center.z) as f32;
                    let d2 = dx2 + dz * dz;
                    if d2 <= r_sq && (!hollow || d2 >= inner_sq) {
                        for y in min.y..=max.y {
                            let idx = x_base | ((y as usize) << 4) | (lz as usize);
                            if blocks[idx] != target {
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

/// Cofa (`redo = false`) lub ponawia (`redo = true`) ostatnią operację WorldEdit gracza.
pub fn edit_undo_or_redo(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    is_redo: bool,
) -> Result<(String, usize), String> {
    let entry = if is_redo {
        core.edit_state
            .pop_redo(sender_id)
            .ok_or_else(|| "Nothing to redo.".to_string())?
    } else {
        core.edit_state
            .pop_undo(sender_id)
            .ok_or_else(|| "Nothing to undo.".to_string())?
    };

    let mut inverse_snaps = Vec::with_capacity(entry.chunks.len());
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_z = i32::MAX;
    let mut max_z = i32::MIN;
    let mut last_dim = DimensionId::Overworld;

    for snap in &entry.chunks {
        let restored = snap.decode_blocks()?;
        let sc = core.world.ensure_chunk_sync(snap.dim, snap.cx, snap.cz);
        let cur_snap = CompressedChunkSnapshot::capture(snap.dim, snap.cx, snap.cz, &sc.chunk.blocks)?;
        inverse_snaps.push(cur_snap);
        *Arc::make_mut(&mut sc.chunk.blocks) = restored;
        sc.chunk.dirty = true;
        sc.chunk.urgent_dirty = true;
        sc.chunk.edit_seq = sc.chunk.edit_seq.wrapping_add(1);
        sc.dirty_disk = true;
        sc.compressed_cache = None;
        sc.compress_pending = false;
        sc.edit_seq = sc.edit_seq.wrapping_add(1);

        last_dim = snap.dim;
        min_x = min_x.min(snap.cx << 4);
        max_x = max_x.max((snap.cx << 4) + 15);
        min_z = min_z.min(snap.cz << 4);
        max_z = max_z.max((snap.cz << 4) + 15);
    }

    let chunks_restored = inverse_snaps.len();
    let label = entry.label.clone();
    let inv = EditHistoryEntry {
        op_id: entry.op_id,
        label: entry.label,
        chunks: inverse_snaps,
    };
    if is_redo {
        core.edit_state.push_undo_keep_redo(sender_id, inv);
    } else {
        core.edit_state.push_redo(sender_id, inv);
    }
    if chunks_restored > 0 {
        core.invalidate_world_chunks_for_players(
            u16::from(last_dim.to_u8()),
            last_dim,
            min_x..=max_x,
            min_z..=max_z,
        );
    }
    Ok((label, chunks_restored))
}
