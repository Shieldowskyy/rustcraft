//! Komendy WorldEdit (`//wand`, `//pos1`, `//pos2`, `//set`, `//replace`, `//walls`, `//sphere`, `//hsphere`,
//! `//cyl`, `//hcyl`, `//copy`, `//cut`, `//paste`, `//rotate`, `//undo`, `//redo`, `//schem` oraz `/we`).

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::{DimensionId, SchematicRotation};

use super::super::block_change::{BlockActor, ChangeCause};
use super::super::commands_region::PlayerSelection;
use super::super::core::ServerCore;
use super::history::PlayerClipboard;
use super::section_ops::{
    edit_cylinder, edit_replace, edit_set, edit_sphere, edit_undo_or_redo, edit_walls,
    parse_block_name,
};
use super::wand::give_worldedit_wand;

/// Podkomendy WorldEdit do autouzupełniania `//<Tab>` oraz `/we <Tab>`.
pub const WORLDEDIT_SUBCOMMANDS: &[&str] = &[
    "copy", "cut", "cyl", "hcyl", "hsphere", "paste", "pos1", "pos2", "redo", "replace", "rotate",
    "schem", "schematic", "set", "sphere", "undo", "walls", "wand",
];

fn sender_pos(core: &ServerCore, sender_id: Option<u32>) -> Option<(u32, DimensionId, IVec3)> {
    let pid = sender_id?;
    let p = core.players.get(&pid)?;
    Some((
        pid,
        DimensionId::from_u8(p.dimension),
        IVec3::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32),
    ))
}

fn require_selection(core: &ServerCore, sender_id: Option<u32>) -> Result<(DimensionId, IVec3, IVec3), String> {
    let pid = sender_id.ok_or_else(|| "WorldEdit selection commands require a player.".to_string())?;
    core.selections
        .get(&pid)
        .and_then(PlayerSelection::bounds)
        .ok_or_else(|| "Set both corners first with //pos1 and //pos2.".to_string())
}

/// Dyspozytor komend WorldEdit wywoływanych zarówno przez `//<cmd>` jak i `/we <cmd>`.
pub fn cmd_worldedit(core: &mut ServerCore, sender_id: Option<u32>, sub: &str, args: &[&str]) {
    match sub {
        "wand" => give_worldedit_wand(core, sender_id),
        "pos1" | "pos2" => {
            let Some((pid, dim, pos)) = sender_pos(core, sender_id) else {
                core.send_system(sender_id, "Only players can set //pos1 or //pos2.");
                return;
            };
            let sel = core.selections.entry(pid).or_default();
            if sub == "pos1" {
                sel.set_pos1(dim, pos);
                let vol = sel.volume().map_or_else(String::new, |v| format!(" ({v} blocks)"));
                core.send_system(sender_id, format!("Pos1 set to ({}, {}, {}){vol}.", pos.x, pos.y, pos.z));
            } else {
                sel.set_pos2(dim, pos);
                let vol = sel.volume().map_or_else(String::new, |v| format!(" ({v} blocks)"));
                core.send_system(sender_id, format!("Pos2 set to ({}, {}, {}){vol}.", pos.x, pos.y, pos.z));
            }
        }
        "set" => {
            let Some(&blk_name) = args.first() else {
                core.send_system(sender_id, "Usage: //set <block>");
                return;
            };
            let Some(blk) = parse_block_name(blk_name) else {
                core.send_system(sender_id, format!("Unknown block '{blk_name}'."));
                return;
            };
            let (dim, min, max) = match require_selection(core, sender_id) {
                Ok(b) => b,
                Err(e) => { core.send_system(sender_id, e); return; }
            };
            match edit_set(core, sender_id, dim, min, max, blk) {
                Ok(r) => core.send_system(
                    sender_id,
                    format!("Set {} block(s) across {} chunk(s) to {:?} (op #{}).", r.changed_blocks, r.chunks_touched, blk, r.op_id),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "replace" => {
            let (Some(&from_name), Some(&to_name)) = (args.first(), args.get(1)) else {
                core.send_system(sender_id, "Usage: //replace <from_block> <to_block>");
                return;
            };
            let (Some(from), Some(to)) = (parse_block_name(from_name), parse_block_name(to_name)) else {
                core.send_system(sender_id, "Unknown block name in //replace.");
                return;
            };
            let (dim, min, max) = match require_selection(core, sender_id) {
                Ok(b) => b,
                Err(e) => { core.send_system(sender_id, e); return; }
            };
            match edit_replace(core, sender_id, dim, min, max, from, to) {
                Ok(r) => core.send_system(
                    sender_id,
                    format!("Replaced {} {:?} -> {:?} across {} chunk(s).", r.changed_blocks, from, to, r.chunks_touched),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "walls" => {
            let Some(&blk_name) = args.first() else {
                core.send_system(sender_id, "Usage: //walls <block>");
                return;
            };
            let Some(blk) = parse_block_name(blk_name) else {
                core.send_system(sender_id, format!("Unknown block '{blk_name}'."));
                return;
            };
            let (dim, min, max) = match require_selection(core, sender_id) {
                Ok(b) => b,
                Err(e) => { core.send_system(sender_id, e); return; }
            };
            match edit_walls(core, sender_id, dim, min, max, blk) {
                Ok(r) => core.send_system(
                    sender_id,
                    format!("Built walls: {} block(s) across {} chunk(s).", r.changed_blocks, r.chunks_touched),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "sphere" | "hsphere" => {
            let (Some(&blk_name), Some(&rad_str)) = (args.first(), args.get(1)) else {
                core.send_system(sender_id, format!("Usage: //{sub} <block> <radius>"));
                return;
            };
            let (Some(blk), Ok(rad)) = (parse_block_name(blk_name), rad_str.parse::<i32>()) else {
                core.send_system(sender_id, "Invalid block or radius.");
                return;
            };
            let Some((_, dim, center)) = sender_pos(core, sender_id) else {
                core.send_system(sender_id, "Requires a player location.");
                return;
            };
            match edit_sphere(core, sender_id, dim, center, rad, blk, sub == "hsphere") {
                Ok(r) => core.send_system(
                    sender_id,
                    format!("Generated {sub}: {} block(s) across {} chunk(s).", r.changed_blocks, r.chunks_touched),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "cyl" | "hcyl" => {
            let (Some(&blk_name), Some(&rad_str)) = (args.first(), args.get(1)) else {
                core.send_system(sender_id, format!("Usage: //{sub} <block> <radius> [height]"));
                return;
            };
            let height = args.get(2).and_then(|s| s.parse::<i32>().ok()).unwrap_or(1);
            let (Some(blk), Ok(rad)) = (parse_block_name(blk_name), rad_str.parse::<i32>()) else {
                core.send_system(sender_id, "Invalid block or radius.");
                return;
            };
            let Some((_, dim, center)) = sender_pos(core, sender_id) else {
                core.send_system(sender_id, "Requires a player location.");
                return;
            };
            match edit_cylinder(core, sender_id, dim, center, rad, height, blk, sub == "hcyl") {
                Ok(r) => core.send_system(
                    sender_id,
                    format!("Generated {sub}: {} block(s) across {} chunk(s).", r.changed_blocks, r.chunks_touched),
                ),
                Err(e) => core.send_system(sender_id, e),
            }
        }
        "copy" | "cut" => {
            let (dim, min, max) = match require_selection(core, sender_id) {
                Ok(b) => b,
                Err(e) => { core.send_system(sender_id, e); return; }
            };
            match core.capture_schematic(u16::from(dim.to_u8()), min, max, Vec::new()) {
                Ok(schem) => {
                    let vol = schem.volume();
                    core.edit_state.clipboards.insert(
                        sender_id,
                        PlayerClipboard {
                            schematic: schem,
                            rotation: SchematicRotation::Deg0,
                        },
                    );
                    if sub == "cut" {
                        let _ = edit_set(core, sender_id, dim, min, max, BlockId::Air);
                    }
                    core.send_system(sender_id, format!("{} {vol} block(s) to clipboard.", if sub == "cut" { "Cut" } else { "Copied" }));
                }
                Err(e) => core.send_system(sender_id, format!("Clipboard capture failed: {e}")),
            }
        }
        "rotate" => {
            let deg = args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(90).rem_euclid(360);
            let Some(cb) = core.edit_state.clipboards.get_mut(&sender_id) else {
                core.send_system(sender_id, "Clipboard is empty. Use //copy first.");
                return;
            };
            let cur = match cb.rotation {
                SchematicRotation::Deg0 => 0,
                SchematicRotation::Deg90 => 90,
                SchematicRotation::Deg180 => 180,
                SchematicRotation::Deg270 => 270,
            };
            cb.rotation = match (cur + deg).rem_euclid(360) {
                90 => SchematicRotation::Deg90,
                180 => SchematicRotation::Deg180,
                270 => SchematicRotation::Deg270,
                _ => SchematicRotation::Deg0,
            };
            let new_rot = cb.rotation;
            core.send_system(sender_id, format!("Clipboard rotation is now {:?}.", new_rot));
        }
        "paste" => {
            let ignore_air = args.iter().any(|a| *a == "-a" || *a == "--ignore-air");
            let Some((_, dim, origin)) = sender_pos(core, sender_id) else {
                core.send_system(sender_id, "Requires a player location.");
                return;
            };
            let Some(cb) = core.edit_state.clipboards.get(&sender_id).cloned() else {
                core.send_system(sender_id, "Clipboard is empty. Use //copy or //schem load first.");
                return;
            };
            let op_id = core.block_changes.alloc_op_id();
            let actor = sender_id.map_or(BlockActor::Console, BlockActor::Player);
            match core.paste_schematic_by(
                u16::from(dim.to_u8()),
                &cb.schematic,
                origin,
                cb.rotation,
                ignore_air,
                actor,
                ChangeCause::Edit(op_id),
            ) {
                Ok(res) => core.send_system(sender_id, format!("Pasted {} block(s) at ({},{},{}).", res.placed_blocks, origin.x, origin.y, origin.z)),
                Err(e) => core.send_system(sender_id, format!("Paste failed: {e}")),
            }
        }
        "undo" => match edit_undo_or_redo(core, sender_id, false) {
            Ok((lbl, chunks)) => core.send_system(sender_id, format!("Undid '{lbl}' ({chunks} chunk(s) restored).")),
            Err(e) => core.send_system(sender_id, e),
        },
        "redo" => match edit_undo_or_redo(core, sender_id, true) {
            Ok((lbl, chunks)) => core.send_system(sender_id, format!("Redid '{lbl}' ({chunks} chunk(s) restored).")),
            Err(e) => core.send_system(sender_id, e),
        },
        "schem" | "schematic" => {
            let (Some(&act), Some(&name)) = (args.first(), args.get(1)) else {
                core.send_system(sender_id, "Usage: //schem <save|load> <name>");
                return;
            };
            match act.to_ascii_lowercase().as_str() {
                "save" => {
                    let Some(cb) = core.edit_state.clipboards.get(&sender_id).cloned() else {
                        core.send_system(sender_id, "Clipboard is empty. Use //copy first.");
                        return;
                    };
                    core.worlds.register_schematic(name.to_string(), cb.schematic);
                    core.send_system(sender_id, format!("Saved schematic '{name}'."));
                }
                "load" => match core.worlds.get_or_load_schematic(name) {
                    Ok(schem) => {
                        let vol = schem.volume();
                        core.edit_state.clipboards.insert(
                            sender_id,
                            PlayerClipboard {
                                schematic: schem,
                                rotation: SchematicRotation::Deg0,
                            },
                        );
                        core.send_system(sender_id, format!("Loaded schematic '{name}' ({vol} blocks) into clipboard."));
                    }
                    Err(e) => core.send_system(sender_id, format!("Failed to load schematic '{name}': {e}")),
                },
                _ => core.send_system(sender_id, "Usage: //schem <save|load> <name>"),
            }
        }
        _ => core.send_system(
            sender_id,
            "Usage: //wand | //pos1 | //pos2 | //set | //replace | //walls | //sphere | //cyl | //copy | //cut | //paste | //rotate | //undo | //redo | //schem",
        ),
    }
}
