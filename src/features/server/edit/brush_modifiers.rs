//! Modyfikatory aktywnego pędzla (`//mask`, `//gmask`, `//size`, `//mat`) oraz daleki raycast DDA (`160` bloków)
//! wywoływany przy użyciu pędzla PPM (`UseHeldItem`) po stronie `ServerCore`.

use crate::core::math::{IVec3, Vec3};
use crate::features::physics::traverse_voxels;
use crate::features::world::{DimensionId, CHUNK_SIZE_Y};

use super::super::commands_region::PlayerSelection;
use super::super::core::ServerCore;
use super::super::permissions::PermissionLevel;
use super::brush::{held_brush_id, sync_held_brush_meta, MAX_BRUSH_RANGE};
use super::brush_ops::{
    apply_brush_stroke, BrushShape, MAX_BRUSH_RADIUS, MAX_SMOOTH_RADIUS,
};
use super::pattern::{BlockMask, BlockPattern};

pub fn cmd_mask(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str], global: bool) {
    let Some(pid) = sender_id else {
        core.send_system(sender_id, "Mask commands require a player.");
        return;
    };
    let clear = args.is_empty()
        || matches!(
            args[0].to_ascii_lowercase().as_str(),
            "none" | "off" | "clear"
        );
    if global {
        if clear {
            core.edit_state.global_masks.remove(&pid);
            core.send_system(sender_id, "Global brush mask cleared.");
        } else {
            match BlockMask::parse(&args.join(",")) {
                Ok(mask) => {
                    let desc = mask.describe().to_string();
                    core.edit_state.global_masks.insert(pid, mask);
                    core.send_system(sender_id, format!("Global mask set to '{desc}'."));
                }
                Err(e) => core.send_system(sender_id, e),
            }
        }
        return;
    }

    let Some(bid) = held_brush_id(core, pid) else {
        core.send_system(
            sender_id,
            "Hold a brush tool first (bind with //br ...), or use //gmask for a global mask.",
        );
        return;
    };
    if clear {
        if let Some(b) = core.edit_state.brushes.get_mut(&bid) {
            b.mask = None;
        }
        sync_held_brush_meta(core, pid, bid);
        core.send_system(sender_id, "Brush mask cleared.");
    } else {
        match BlockMask::parse(&args.join(",")) {
            Ok(mask) => {
                let desc = mask.describe().to_string();
                if let Some(b) = core.edit_state.brushes.get_mut(&bid) {
                    b.mask = Some(mask);
                }
                sync_held_brush_meta(core, pid, bid);
                core.send_system(sender_id, format!("Brush mask set to '{desc}'."));
            }
            Err(e) => core.send_system(sender_id, e),
        }
    }
}

pub fn cmd_size(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str]) {
    let Some(pid) = sender_id else {
        core.send_system(sender_id, "Requires a player.");
        return;
    };
    if let Some(bid) = held_brush_id(core, pid) {
        let Some(r_str) = args.first() else {
            if let Some(b) = core.edit_state.brushes.get(&bid) {
                core.send_system(sender_id, format!("Held {}", b.item_display_name()));
            }
            return;
        };
        let Ok(new_r) = r_str.parse::<i32>() else {
            core.send_system(sender_id, "Usage: //size <radius>");
            return;
        };
        if let Some(b) = core.edit_state.brushes.get_mut(&bid) {
            match &mut b.shape {
                BrushShape::Sphere { radius, .. } | BrushShape::Cylinder { radius, .. } => {
                    if !(1..=MAX_BRUSH_RADIUS).contains(&new_r) {
                        core.send_system(
                            sender_id,
                            format!("Brush radius must be 1..={MAX_BRUSH_RADIUS}."),
                        );
                        return;
                    }
                    *radius = new_r;
                }
                BrushShape::Smooth { radius, .. } => {
                    if !(1..=MAX_SMOOTH_RADIUS).contains(&new_r) {
                        core.send_system(
                            sender_id,
                            format!("Smooth brush radius must be 1..={MAX_SMOOTH_RADIUS}."),
                        );
                        return;
                    }
                    *radius = new_r;
                }
                BrushShape::Clipboard { .. } => {
                    core.send_system(
                        sender_id,
                        "Clipboard brush size is determined by clipboard dimensions.",
                    );
                    return;
                }
            }
        }
        sync_held_brush_meta(core, pid, bid);
        core.send_system(sender_id, format!("Brush radius set to {new_r}."));
        return;
    }

    if let Some((dim, min, max)) = core.selections.get(&pid).and_then(PlayerSelection::bounds) {
        let dx = max.x - min.x + 1;
        let dy = max.y - min.y + 1;
        let dz = max.z - min.z + 1;
        let vol = (dx as u64) * (dy as u64) * (dz as u64);
        core.send_system(
            sender_id,
            format!("Selection [{dim:?}]: {dx}x{dy}x{dz} ({vol} blocks)."),
        );
    } else {
        core.send_system(
            sender_id,
            "Hold a brush to change its radius (//size <r>) or select corners with //wand.",
        );
    }
}

pub fn cmd_mat(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str]) {
    let Some(pid) = sender_id else {
        core.send_system(sender_id, "Requires a player.");
        return;
    };
    let Some(&pat_raw) = args.first() else {
        core.send_system(sender_id, "Usage: //mat <pattern>");
        return;
    };
    let Some(bid) = held_brush_id(core, pid) else {
        core.send_system(sender_id, "Hold a sphere or cylinder brush item first.");
        return;
    };
    let pattern = match BlockPattern::parse(pat_raw) {
        Ok(p) => p,
        Err(e) => {
            core.send_system(sender_id, e);
            return;
        }
    };
    let desc = pattern.describe();
    if let Some(b) = core.edit_state.brushes.get_mut(&bid) {
        match &mut b.shape {
            BrushShape::Sphere { pattern: p, .. } | BrushShape::Cylinder { pattern: p, .. } => {
                *p = pattern;
            }
            _ => {
                core.send_system(sender_id, "Held brush does not use a block material pattern.");
                return;
            }
        }
    }
    sync_held_brush_meta(core, pid, bid);
    core.send_system(sender_id, format!("Brush material set to {desc}."));
}

fn raycast_server_brush_target(
    core: &mut ServerCore,
    dim: DimensionId,
    origin: Vec3,
    yaw: f32,
    pitch: f32,
) -> Option<IVec3> {
    let cp = pitch.cos();
    let dir = Vec3::new(yaw.cos() * cp, pitch.sin(), yaw.sin() * cp).normalized();
    if dir.length_sq() < 1e-8 {
        return None;
    }
    let mut ensured_chunk: Option<(i32, i32)> = None;
    traverse_voxels(origin, dir, MAX_BRUSH_RANGE, |pos, _, _| {
        if !(0..CHUNK_SIZE_Y).contains(&pos.y) {
            return None;
        }
        let ck = (pos.x >> 4, pos.z >> 4);
        if ensured_chunk != Some(ck) {
            let _ = core.world.ensure_chunk_sync(dim, ck.0, ck.1);
            ensured_chunk = Some(ck);
        }
        core.world
            .get_block(dim, pos)
            .is_targetable()
            .then_some(pos)
    })
}

/// Obsługuje PPM (`UseHeldItem`) dla narzędzia z przypisanym pędzlem WorldEdit (z raycastem DDA do 160 bloków).
pub fn try_handle_brush_use(
    core: &mut ServerCore,
    player_id: u32,
    dimension: u8,
    client_target: Option<(i32, i32, i32)>,
) -> bool {
    let Some(bid) = held_brush_id(core, player_id) else {
        return false;
    };
    let Some(binding) = core.edit_state.brushes.get(&bid).cloned() else {
        return false;
    };
    let Some((perm, origin, yaw, pitch)) = core.players.get(&player_id).and_then(|p| {
        (!p.is_dead && p.dimension == dimension).then_some((
            p.permission_level,
            Vec3::new(p.x, p.y, p.z),
            p.yaw,
            p.pitch,
        ))
    }) else {
        return true;
    };
    if perm < PermissionLevel::Admin {
        core.send_system(
            Some(player_id),
            "You do not have permission to use WorldEdit commands.",
        );
        return true;
    }
    let dim = DimensionId::from_u8(dimension);
    let max_sq = (MAX_BRUSH_RANGE + 4.0) * (MAX_BRUSH_RANGE + 4.0);
    let resolved_target = client_target
        .and_then(|(x, y, z)| {
            if !(0..CHUNK_SIZE_Y).contains(&y) {
                return None;
            }
            let dx = (x as f32 + 0.5) - origin.x;
            let dy = (y as f32 + 0.5) - origin.y;
            let dz = (z as f32 + 0.5) - origin.z;
            (dx * dx + dy * dy + dz * dz <= max_sq).then_some(IVec3::new(x, y, z))
        })
        .or_else(|| raycast_server_brush_target(core, dim, origin, yaw, pitch));

    let Some(target) = resolved_target else {
        return true;
    };
    let gmask = core.edit_state.global_masks.get(&player_id).cloned();
    if let Err(e) = apply_brush_stroke(core, player_id, dim, target, &binding, gmask.as_ref()) {
        core.send_system(Some(player_id), e);
    }
    true
}
