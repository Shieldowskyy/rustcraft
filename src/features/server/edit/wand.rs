//! Różdżka WorldEdit (`//wand`): rejestracja metadanych `worldedit:wand` w `ItemMetaStore`,
//! wręczanie niezniszczalnej drewnianej siekiery oraz bezinwazyjne zaznaczanie `Pos1` (LPM) i `Pos2` (PPM).

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::net::protocol::ItemMetaEntry;
use crate::features::player::ItemStack;
use crate::features::world::{DimensionId, CHUNK_SIZE_Y};

use super::super::api::OwnerId;
use super::super::core::ServerCore;
use super::super::inventory_auth::{add_server_item_meta, emit_inventory_sync};
use super::super::permissions::PermissionLevel;

/// Tag `ItemMetaEntry` identyfikujący różdżkę WorldEdit (`//wand`) po stronie klienta i serwera.
pub const WORLDEDIT_WAND_TAG: &str = "worldedit:wand";
const WAND_REACH_SQ: f32 = 9.5 * 9.5;

/// Zwraca `true`, jeśli gracz trzyma w aktywnym slocie hotbara różdżkę WorldEdit (`worldedit:wand`).
pub fn is_player_holding_wand(core: &ServerCore, player_id: u32) -> bool {
    let Some(p) = core.players.get(&player_id) else {
        return false;
    };
    let Some(Some(stack)) = p.inventory.hotbar.get(p.selected_hotbar_slot as usize) else {
        return false;
    };
    stack.meta_id > 0
        && core
            .api
            .item_meta
            .get(stack.meta_id)
            .is_some_and(|m| m.tag == WORLDEDIT_WAND_TAG)
}

/// Obsługuje kliknięcie bloku różdżką WorldEdit (`is_pos2 = false` dla LPM/Pos1, `true` dla PPM/Pos2).
/// Zwraca `true`, jeśli gracz trzyma różdżkę i interakcja została przejęta (bez niszczenia/użycia bloku).
pub fn try_handle_wand_selection(
    core: &mut ServerCore,
    player_id: u32,
    dimension: u8,
    pos: IVec3,
    is_pos2: bool,
) -> bool {
    if !is_player_holding_wand(core, player_id) {
        return false;
    }
    let Some(p) = core.players.get(&player_id) else {
        return false;
    };
    if p.is_dead || p.dimension != dimension || !(0..CHUNK_SIZE_Y).contains(&pos.y) {
        return true;
    }
    let dx = (pos.x as f32 + 0.5) - p.x;
    let dy = (pos.y as f32 + 0.5) - p.y;
    let dz = (pos.z as f32 + 0.5) - p.z;
    if dx * dx + dy * dy + dz * dz > WAND_REACH_SQ {
        return true;
    }
    if p.permission_level < PermissionLevel::Admin {
        core.send_system(
            Some(player_id),
            "You do not have permission to use WorldEdit commands.",
        );
        return true;
    }
    let dim = DimensionId::from_u8(dimension);
    let sel = core.selections.entry(player_id).or_default();
    if is_pos2 {
        sel.set_pos2(dim, pos);
        let vol = sel.volume().map_or_else(String::new, |v| format!(" ({v} blocks)"));
        core.send_system(
            Some(player_id),
            format!("Pos2 set to ({}, {}, {}){vol}.", pos.x, pos.y, pos.z),
        );
    } else {
        sel.set_pos1(dim, pos);
        let vol = sel.volume().map_or_else(String::new, |v| format!(" ({v} blocks)"));
        core.send_system(
            Some(player_id),
            format!("Pos1 set to ({}, {}, {}){vol}.", pos.x, pos.y, pos.z),
        );
    }
    true
}

pub(super) fn give_worldedit_wand(core: &mut ServerCore, sender_id: Option<u32>) {
    let Some(pid) = sender_id else {
        core.send_system(sender_id, "Only players can receive a WorldEdit wand.");
        return;
    };
    if is_player_holding_wand(core, pid) {
        core.send_system(
            sender_id,
            "WorldEdit Wand is already in your hand (Left-click: Pos1, Right-click: Pos2).",
        );
        return;
    }
    let meta_id = core.api.item_meta.register(
        OwnerId::CORE,
        ItemMetaEntry {
            meta_id: 0,
            name: "WorldEdit Wand".to_string(),
            lore: vec![
                "Left-click block: set Pos1".to_string(),
                "Right-click block: set Pos2".to_string(),
            ],
            tag: WORLDEDIT_WAND_TAG.to_string(),
            glint: true,
            unbreakable: true,
            color: Some([215, 130, 255]),
        },
    );
    core.flush_api_sync();

    let max_dur = BlockId::WoodenAxe.max_durability();
    let Some(p) = core.players.get_mut(&pid) else {
        return;
    };
    let selected = (p.selected_hotbar_slot as usize).min(p.inventory.hotbar.len().saturating_sub(1));
    let placed = if p.inventory.hotbar[selected].is_none() {
        p.inventory.hotbar[selected] =
            Some(ItemStack::with_meta(BlockId::WoodenAxe, 1, max_dur, meta_id));
        true
    } else {
        add_server_item_meta(&mut p.inventory, BlockId::WoodenAxe, 1, max_dur, meta_id) == 0
    };

    if placed {
        emit_inventory_sync(core, pid);
        core.send_system(
            sender_id,
            "Given WorldEdit Wand (Left-click block: Pos1, Right-click block: Pos2).",
        );
    } else {
        core.send_system(sender_id, "Your inventory is full.");
    }
}
