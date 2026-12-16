//! Wiązanie i odpinanie pędzli WorldEdit na trzymanym narzędziu (`//brush` / `/br`: `sphere`, `cyl`, `smooth`, `clipboard`, `none`).

use crate::features::net::protocol::ItemMetaEntry;

use super::super::api::OwnerId;
use super::super::core::ServerCore;
use super::super::inventory_auth::emit_inventory_sync;
use super::brush_ops::{
    BrushBinding, BrushShape, MAX_BRUSH_HEIGHT, MAX_BRUSH_RADIUS, MAX_SMOOTH_ITERS,
    MAX_SMOOTH_RADIUS,
};
use super::pattern::{BlockMask, BlockPattern};
use super::wand::WORLDEDIT_WAND_TAG;

/// Prefiks tagu `ItemMetaEntry` dla narzędzi z przypisanym pędzlem (`worldedit:brush:<id>`).
pub const WORLDEDIT_BRUSH_TAG_PREFIX: &str = "worldedit:brush:";
/// Maksymalny zasięg malowania pędzlem WorldEdit w blokach.
pub const MAX_BRUSH_RANGE: f32 = 160.0;

pub const BRUSH_SUBCOMMANDS: &[&str] = &[
    "clipboard", "cyl", "cylinder", "hcyl", "hsphere", "info", "none", "off", "smooth", "sphere",
    "unbind",
];

pub(super) fn held_brush_id(core: &ServerCore, player_id: u32) -> Option<u32> {
    let p = core.players.get(&player_id)?;
    let stack = (*p.inventory.hotbar.get(p.selected_hotbar_slot as usize)?)?;
    if stack.meta_id == 0 {
        return None;
    }
    let meta = core.api.item_meta.get(stack.meta_id)?;
    meta.tag
        .strip_prefix(WORLDEDIT_BRUSH_TAG_PREFIX)
        .and_then(|s| s.parse::<u32>().ok())
}

pub fn is_player_holding_brush(core: &ServerCore, player_id: u32) -> bool {
    held_brush_id(core, player_id)
        .is_some_and(|bid| core.edit_state.brushes.contains_key(&bid))
}

pub(super) fn sync_held_brush_meta(core: &mut ServerCore, player_id: u32, brush_id: u32) {
    let Some(binding) = core.edit_state.brushes.get(&brush_id).cloned() else {
        return;
    };
    let meta_id = core.api.item_meta.register(
        OwnerId::CORE,
        ItemMetaEntry {
            meta_id: 0,
            name: binding.item_display_name(),
            lore: binding.item_lore(),
            tag: format!("{WORLDEDIT_BRUSH_TAG_PREFIX}{brush_id}"),
            glint: true,
            unbreakable: true,
            color: Some([110, 210, 255]),
        },
    );
    core.flush_api_sync();
    if let Some(p) = core.players.get_mut(&player_id) {
        let slot = (p.selected_hotbar_slot as usize).min(p.inventory.hotbar.len().saturating_sub(1));
        if let Some(stack) = &mut p.inventory.hotbar[slot] {
            stack.meta_id = meta_id;
        }
    }
    emit_inventory_sync(core, player_id);
}

fn bind_shape_to_held_item(core: &mut ServerCore, player_id: u32, shape: BrushShape) -> Result<u32, String> {
    let held_meta_id = {
        let p = core
            .players
            .get(&player_id)
            .ok_or_else(|| "Only players can bind brushes.".to_string())?;
        let slot = (p.selected_hotbar_slot as usize).min(p.inventory.hotbar.len().saturating_sub(1));
        let stack = p.inventory.hotbar[slot]
            .ok_or_else(|| "Hold a tool or item in your hand to bind a brush.".to_string())?;
        stack.meta_id
    };
    if held_meta_id > 0
        && core
            .api
            .item_meta
            .get(held_meta_id)
            .is_some_and(|m| m.tag == WORLDEDIT_WAND_TAG)
    {
        return Err("Cannot bind a brush to the WorldEdit wand; hold another tool or item.".to_string());
    }
    let existing_id = held_brush_id(core, player_id);
    let preserved_mask = existing_id
        .and_then(|id| core.edit_state.brushes.get(&id))
        .and_then(|b| b.mask.clone());
    let brush_id = existing_id.unwrap_or_else(|| core.edit_state.alloc_brush_id());
    core.edit_state.brushes.insert(
        brush_id,
        BrushBinding {
            shape,
            mask: preserved_mask,
        },
    );
    sync_held_brush_meta(core, player_id, brush_id);
    Ok(brush_id)
}

pub fn cmd_brush(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str]) {
    let Some(pid) = sender_id else {
        core.send_system(sender_id, "Brush commands can only be used by a player.");
        return;
    };
    let Some(sub) = args.first().map(|s| s.to_ascii_lowercase()) else {
        if let Some(bid) = held_brush_id(core, pid) {
            if let Some(b) = core.edit_state.brushes.get(&bid) {
                let mask_txt = b.mask.as_ref().map_or("none", BlockMask::describe);
                core.send_system(
                    sender_id,
                    format!("Active {} | mask: {mask_txt}", b.item_display_name()),
                );
                return;
            }
        }
        core.send_system(
            sender_id,
            "Usage: //br <sphere|cyl|smooth|clipboard|none> ... (alias: /br)",
        );
        return;
    };
    let rest = &args[1..];
    match sub.as_str() {
        "none" | "off" | "unbind" | "clear" => {
            if let Some(bid) = held_brush_id(core, pid) {
                core.edit_state.brushes.remove(&bid);
                if let Some(p) = core.players.get_mut(&pid) {
                    let slot = (p.selected_hotbar_slot as usize)
                        .min(p.inventory.hotbar.len().saturating_sub(1));
                    if let Some(st) = &mut p.inventory.hotbar[slot] {
                        st.meta_id = 0;
                    }
                }
                emit_inventory_sync(core, pid);
                core.send_system(sender_id, "Brush unbound from held item.");
            } else {
                core.send_system(sender_id, "Held item has no brush bound.");
            }
        }
        "info" => cmd_brush(core, sender_id, &[]),
        "sphere" | "s" | "hsphere" => {
            let pos_args: Vec<&str> = rest
                .iter()
                .copied()
                .filter(|&a| a != "-h" && a != "--hollow")
                .collect();
            let hollow = sub == "hsphere" || pos_args.len() != rest.len();
            let Some(&pat_raw) = pos_args.first() else {
                core.send_system(sender_id, "Usage: //br sphere [-h] <pattern> [radius]");
                return;
            };
            let pattern = match BlockPattern::parse(pat_raw) {
                Ok(p) => p,
                Err(e) => {
                    core.send_system(sender_id, e);
                    return;
                }
            };
            let radius = match pos_args.get(1) {
                Some(r_str) => match r_str.parse::<i32>() {
                    Ok(r) if (1..=MAX_BRUSH_RADIUS).contains(&r) => r,
                    _ => {
                        core.send_system(
                            sender_id,
                            format!("Brush sphere radius must be 1..={MAX_BRUSH_RADIUS}."),
                        );
                        return;
                    }
                },
                None => 3,
            };
            let desc = pattern.describe();
            match bind_shape_to_held_item(
                core,
                pid,
                BrushShape::Sphere {
                    pattern,
                    radius,
                    hollow,
                },
            ) {
                Ok(_) => core.send_system(
                    sender_id,
                    format!(
                        "Bound {}sphere brush (pattern={desc}, radius={radius}).",
                        if hollow { "hollow " } else { "" }
                    ),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "cyl" | "cylinder" | "c" | "hcyl" => {
            let pos_args: Vec<&str> = rest
                .iter()
                .copied()
                .filter(|&a| a != "-h" && a != "--hollow")
                .collect();
            let hollow = sub == "hcyl" || pos_args.len() != rest.len();
            let Some(&pat_raw) = pos_args.first() else {
                core.send_system(sender_id, "Usage: //br cyl [-h] <pattern> [radius] [height]");
                return;
            };
            let pattern = match BlockPattern::parse(pat_raw) {
                Ok(p) => p,
                Err(e) => {
                    core.send_system(sender_id, e);
                    return;
                }
            };
            let radius = match pos_args.get(1) {
                Some(r_str) => match r_str.parse::<i32>() {
                    Ok(r) if (1..=MAX_BRUSH_RADIUS).contains(&r) => r,
                    _ => {
                        core.send_system(
                            sender_id,
                            format!("Brush cylinder radius must be 1..={MAX_BRUSH_RADIUS}."),
                        );
                        return;
                    }
                },
                None => 3,
            };
            let height = match pos_args.get(2) {
                Some(h_str) => match h_str.parse::<i32>() {
                    Ok(h) if (1..=MAX_BRUSH_HEIGHT).contains(&h) => h,
                    _ => {
                        core.send_system(
                            sender_id,
                            format!("Brush cylinder height must be 1..={MAX_BRUSH_HEIGHT}."),
                        );
                        return;
                    }
                },
                None => 1,
            };
            let desc = pattern.describe();
            match bind_shape_to_held_item(
                core,
                pid,
                BrushShape::Cylinder {
                    pattern,
                    radius,
                    height,
                    hollow,
                },
            ) {
                Ok(_) => core.send_system(
                    sender_id,
                    format!(
                        "Bound {}cylinder brush (pattern={desc}, radius={radius}, height={height}).",
                        if hollow { "hollow " } else { "" }
                    ),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "smooth" | "sm" => {
            let radius = match rest.first() {
                Some(r_str) => match r_str.parse::<i32>() {
                    Ok(r) if (1..=MAX_SMOOTH_RADIUS).contains(&r) => r,
                    _ => {
                        core.send_system(
                            sender_id,
                            format!("Smooth brush radius must be 1..={MAX_SMOOTH_RADIUS}."),
                        );
                        return;
                    }
                },
                None => 3,
            };
            let iterations = match rest.get(1) {
                Some(i_str) => match i_str.parse::<u8>() {
                    Ok(it) if (1..=MAX_SMOOTH_ITERS).contains(&it) => it,
                    _ => {
                        core.send_system(
                            sender_id,
                            format!("Smooth iterations must be 1..={MAX_SMOOTH_ITERS}."),
                        );
                        return;
                    }
                },
                None => 1,
            };
            match bind_shape_to_held_item(core, pid, BrushShape::Smooth { radius, iterations }) {
                Ok(_) => core.send_system(
                    sender_id,
                    format!("Bound smooth brush (radius={radius}, iterations={iterations})."),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "clipboard" | "copy" | "paste" => {
            if !core.edit_state.clipboards.contains_key(&Some(pid)) {
                core.send_system(
                    sender_id,
                    "Clipboard is empty. Use //copy or //schem load before binding //br clipboard.",
                );
                return;
            }
            let ignore_air = rest.iter().any(|&a| a == "-a" || a == "--ignore-air");
            let center_y = rest.iter().any(|&a| a == "-c" || a == "-o" || a == "--center");
            match bind_shape_to_held_item(
                core,
                pid,
                BrushShape::Clipboard {
                    ignore_air,
                    center_y,
                },
            ) {
                Ok(_) => core.send_system(
                    sender_id,
                    format!(
                        "Bound clipboard brush (ignore_air={ignore_air}, center_y={center_y})."
                    ),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        _ => core.send_system(
            sender_id,
            "Usage: //br <sphere|hsphere|cyl|hcyl|smooth|clipboard|none> ...",
        ),
    }
}
