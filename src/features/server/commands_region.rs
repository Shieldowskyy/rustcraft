//! Komendy WorldGuard (`/rg`, `/region`) oraz współdzielony z WorldEdit stan zaznaczeń (`PlayerSelection`).
//! Obsługuje define, redefine, remove, flag, priority, parent, właścicieli/członków, info i list.

use crate::core::math::IVec3;
use crate::features::world::DimensionId;

use super::api::{OwnerId, Region, RegionFlags, RegionShape, GLOBAL_REGION_ID};
use super::core::ServerCore;

/// Zaznaczenie dwóch narożników (współdzielone między `/rg` WorldGuard i `//pos1`/`//pos2` WorldEdit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerSelection {
    pub dimension: Option<DimensionId>,
    pub pos1: Option<IVec3>,
    pub pos2: Option<IVec3>,
}

impl PlayerSelection {
    pub fn set_pos1(&mut self, dim: DimensionId, pos: IVec3) {
        if self.dimension != Some(dim) {
            self.dimension = Some(dim);
            self.pos2 = None;
        }
        self.pos1 = Some(pos);
    }

    pub fn set_pos2(&mut self, dim: DimensionId, pos: IVec3) {
        if self.dimension != Some(dim) {
            self.dimension = Some(dim);
            self.pos1 = None;
        }
        self.pos2 = Some(pos);
    }

    pub fn bounds(&self) -> Option<(DimensionId, IVec3, IVec3)> {
        let dim = self.dimension?;
        let a = self.pos1?;
        let b = self.pos2?;
        let min = IVec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z));
        let max = IVec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z));
        Some((dim, min, max))
    }

    pub fn volume(&self) -> Option<u64> {
        let (_, min, max) = self.bounds()?;
        let dx = (max.x as i64 - min.x as i64 + 1).max(0) as u64;
        let dy = (max.y as i64 - min.y as i64 + 1).max(0) as u64;
        let dz = (max.z as i64 - min.z as i64 + 1).max(0) as u64;
        Some(dx.saturating_mul(dy).saturating_mul(dz))
    }
}

fn sender_block_and_dim(core: &ServerCore, sender_id: Option<u32>) -> Option<(u32, DimensionId, IVec3)> {
    let pid = sender_id?;
    let p = core.players.get(&pid)?;
    Some((
        pid,
        DimensionId::from_u8(p.dimension),
        IVec3::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32),
    ))
}

fn parse_flag_value(raw: &str) -> Result<Option<bool>, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "allow" | "true" | "on" | "yes" => Ok(Some(true)),
        "deny" | "false" | "off" | "no" => Ok(Some(false)),
        "none" | "clear" | "unset" | "inherit" => Ok(None),
        _ => Err(format!("Invalid flag value '{raw}'. Use allow, deny, or none.")),
    }
}

/// Dyspozytor komend `/rg ...` (alias `/region`).
pub(super) fn cmd_region(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str]) {
    let Some(sub) = args.first().map(|s| s.to_ascii_lowercase()) else {
        core.send_system(
            sender_id,
            "Usage: /rg <pos1|pos2|define|redefine|remove|flag|priority|parent|addowner|removeowner|addmember|removemember|info|list>",
        );
        return;
    };

    match sub.as_str() {
        "pos1" | "pos2" => {
            let Some((pid, dim, pos)) = sender_block_and_dim(core, sender_id) else {
                core.send_system(sender_id, "This subcommand can only be used by a player.");
                return;
            };
            let sel = core.selections.entry(pid).or_default();
            if sub == "pos1" {
                sel.set_pos1(dim, pos);
                core.send_system(sender_id, format!("Selection pos1 set to ({}, {}, {}).", pos.x, pos.y, pos.z));
            } else {
                sel.set_pos2(dim, pos);
                let vol_txt = sel.volume().map_or_else(String::new, |v| format!(" ({v} blocks)"));
                core.send_system(
                    sender_id,
                    format!("Selection pos2 set to ({}, {}, {}){vol_txt}.", pos.x, pos.y, pos.z),
                );
            }
        }
        "define" | "redefine" => {
            let Some(&id) = args.get(1) else {
                core.send_system(sender_id, format!("Usage: /rg {sub} <id>"));
                return;
            };
            if id.eq_ignore_ascii_case(GLOBAL_REGION_ID) {
                core.send_system(sender_id, "Cannot redefine __global__; use /rg flag __global__ <flag> <val>.");
                return;
            }
            let Some(pid) = sender_id else {
                core.send_system(sender_id, "Defining a region by selection requires a player.");
                return;
            };
            let Some((dim, min, max)) = core.selections.get(&pid).and_then(PlayerSelection::bounds) else {
                core.send_system(sender_id, "Set both positions first using /rg pos1 and /rg pos2 (or //pos1 //pos2).");
                return;
            };
            if sub == "define" && core.api.regions.get(id).is_some() {
                core.send_system(sender_id, format!("Region '{id}' already exists. Use /rg redefine {id}."));
                return;
            }
            let mut region = core
                .api
                .regions
                .get(id)
                .cloned()
                .unwrap_or_else(|| Region::new(id, OwnerId::CORE, dim, RegionShape::aabb(min, max), RegionFlags::default()));
            region.dimension = dim;
            region.shape = RegionShape::aabb(min, max);
            core.api.regions.define(region);
            core.send_system(
                sender_id,
                format!(
                    "Region '{id}' saved ({},{},{} -> {},{},{}).",
                    min.x, min.y, min.z, max.x, max.y, max.z
                ),
            );
        }
        "remove" | "delete" => {
            let Some(&id) = args.get(1) else {
                core.send_system(sender_id, "Usage: /rg remove <id>");
                return;
            };
            if core.api.regions.remove(id) {
                core.send_system(sender_id, format!("Removed region '{id}'."));
            } else {
                core.send_system(sender_id, format!("Region '{id}' not found."));
            }
        }
        "flag" => {
            let (Some(&id), Some(&flag_name), Some(&val_raw)) = (args.get(1), args.get(2), args.get(3)) else {
                core.send_system(sender_id, "Usage: /rg flag <id|__global__> <flag> <allow|deny|none>");
                return;
            };
            let val = match parse_flag_value(val_raw) {
                Ok(v) => v,
                Err(e) => {
                    core.send_system(sender_id, e);
                    return;
                }
            };
            let dim = sender_block_and_dim(core, sender_id)
                .map_or(DimensionId::Overworld, |(_, d, _)| d);
            let region = if id.eq_ignore_ascii_case(GLOBAL_REGION_ID) {
                core.api.regions.global_mut(dim)
            } else {
                let Some(r) = core.api.regions.get_mut(id) else {
                    core.send_system(sender_id, format!("Region '{id}' not found."));
                    return;
                };
                r
            };
            if region.flags.set_by_name(flag_name, val) {
                core.send_system(sender_id, format!("Set flag '{flag_name}' on '{id}' to {val_raw}."));
            } else {
                core.send_system(sender_id, format!("Unknown region flag '{flag_name}'."));
            }
        }
        "priority" | "setpriority" => {
            let (Some(&id), Some(&prio_str)) = (args.get(1), args.get(2)) else {
                core.send_system(sender_id, "Usage: /rg priority <id> <int>");
                return;
            };
            let Ok(prio) = prio_str.parse::<i32>() else {
                core.send_system(sender_id, format!("Invalid priority integer '{prio_str}'."));
                return;
            };
            if let Some(r) = core.api.regions.get_mut(id) {
                r.priority = prio;
                core.send_system(sender_id, format!("Set priority of '{id}' to {prio}."));
            } else {
                core.send_system(sender_id, format!("Region '{id}' not found."));
            }
        }
        "parent" | "setparent" => {
            let (Some(&id), Some(&parent_raw)) = (args.get(1), args.get(2)) else {
                core.send_system(sender_id, "Usage: /rg parent <id> <parent_id|none>");
                return;
            };
            let clear = matches!(parent_raw.to_ascii_lowercase().as_str(), "none" | "clear");
            if !clear && (parent_raw == id || core.api.regions.get(parent_raw).is_none()) {
                core.send_system(sender_id, format!("Invalid parent region '{parent_raw}'."));
                return;
            }
            if let Some(r) = core.api.regions.get_mut(id) {
                r.parent = (!clear).then(|| parent_raw.to_string());
                core.send_system(sender_id, format!("Updated parent of '{id}' to {parent_raw}."));
            } else {
                core.send_system(sender_id, format!("Region '{id}' not found."));
            }
        }
        "addowner" | "removeowner" | "addmember" | "removemember" => {
            let (Some(&id), Some(&nick)) = (args.get(1), args.get(2)) else {
                core.send_system(sender_id, format!("Usage: /rg {sub} <id> <player>"));
                return;
            };
            let key = nick.trim().to_ascii_lowercase();
            let Some(r) = core.api.regions.get_mut(id) else {
                core.send_system(sender_id, format!("Region '{id}' not found."));
                return;
            };
            match sub.as_str() {
                "addowner" => { r.owners.insert(key); }
                "removeowner" => { r.owners.remove(&key); }
                "addmember" => { r.members.insert(key); }
                "removemember" => { r.members.remove(&key); }
                _ => {}
            }
            core.send_system(sender_id, format!("Updated membership ({sub}) on '{id}' for '{nick}'."));
        }
        "info" => {
            let target_id = if let Some(&id) = args.get(1) {
                Some(id.to_string())
            } else {
                sender_block_and_dim(core, sender_id)
                    .and_then(|(_, dim, pos)| core.api.regions.regions_at_block(dim, pos).into_iter().next())
            };
            let Some(id) = target_id else {
                core.send_system(sender_id, "No region at your location. Specify /rg info <id>.");
                return;
            };
            let Some(r) = core.api.regions.get(&id) else {
                core.send_system(sender_id, format!("Region '{id}' not found."));
                return;
            };
            core.send_system(
                sender_id,
                format!(
                    "Region '{}' [dim={:?}, prio={}, parent={}]: flags=[{}], owners={}, members={}",
                    r.id,
                    r.dimension,
                    r.priority,
                    r.parent.as_deref().unwrap_or("none"),
                    r.flags.format_summary(),
                    r.owners.len(),
                    r.members.len(),
                ),
            );
        }
        "list" => {
            let mut names: Vec<String> = core
                .api
                .regions
                .all_regions()
                .map(|r| format!("{} (p={})", r.id, r.priority))
                .collect();
            names.sort();
            if names.is_empty() {
                core.send_system(sender_id, "No regions defined.");
            } else {
                core.send_system(sender_id, format!("Regions ({}): {}", names.len(), names.join(", ")));
            }
        }
        _ => core.send_system(sender_id, format!("Unknown /rg subcommand '{sub}'.")),
    }
}
