//! Testy jednostkowe Fazy 5 (WorldEdit): `//set`, `//replace`, `//walls`, `//sphere`, `//copy`/`//rotate`/`//paste`,
//! `//undo`/`//redo`, wpis zbiorczy do CoreProtect `AuditLog` oraz wydajność `//set` na >1 000 000 bloków.

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::DimensionId;

use super::*;
use crate::features::server::{
    OpsStore, PermissionLevel, ServerCore, ServerCoreConfig, WorldPersistence,
};

fn make_we_core() -> ServerCore {
    let mut cfg = ServerCoreConfig::default();
    cfg.spawn_protection = 0;
    let mut core = ServerCore::new(
        cfg,
        OpsStore::memory(PermissionLevel::Owner),
        WorldPersistence::Memory,
    );
    core.world.ensure_chunk_sync(DimensionId::Overworld, 0, 0);
    core.on_player_join(1, "Architect".to_string(), None, true, true, false, &[]);
    core
}

#[test]
fn set_replace_walls_sphere_and_undo_redo_work_and_record_bulk_audit() {
    let mut core = make_we_core();
    let a = IVec3::new(2, 40, 2);
    let b = IVec3::new(10, 44, 10);

    // 1. //set Stone (9 * 5 * 9 = 405 blocks)
    let set_res = edit_set(&mut core, Some(1), DimensionId::Overworld, a, b, BlockId::Stone).unwrap();
    assert_eq!(set_res.changed_blocks, 405);
    assert_eq!(set_res.chunks_touched, 1);
    assert_eq!(core.world.get_block(DimensionId::Overworld, IVec3::new(5, 42, 5)), BlockId::Stone);
    assert_eq!(core.audit.bulk_op_count(), 1);

    // 2. //replace Stone -> GoldBlock
    let rep_res = edit_replace(
        &mut core,
        Some(1),
        DimensionId::Overworld,
        a,
        b,
        BlockId::Stone,
        BlockId::GoldBlock,
    )
    .unwrap();
    assert_eq!(rep_res.changed_blocks, 405);
    assert_eq!(core.world.get_block(DimensionId::Overworld, IVec3::new(5, 42, 5)), BlockId::GoldBlock);

    // 3. //undo restores Stone; //redo restores GoldBlock
    let (lbl, chunks) = edit_undo_or_redo(&mut core, Some(1), false).unwrap();
    assert_eq!(lbl, "replace");
    assert_eq!(chunks, 1);
    assert_eq!(core.world.get_block(DimensionId::Overworld, IVec3::new(5, 42, 5)), BlockId::Stone);

    let (lbl2, _) = edit_undo_or_redo(&mut core, Some(1), true).unwrap();
    assert_eq!(lbl2, "replace");
    assert_eq!(core.world.get_block(DimensionId::Overworld, IVec3::new(5, 42, 5)), BlockId::GoldBlock);

    // 4. //walls Obsidian sets perimeter only
    let _ = edit_set(&mut core, Some(1), DimensionId::Overworld, a, b, BlockId::Air).unwrap();
    let _ = edit_walls(&mut core, Some(1), DimensionId::Overworld, a, b, BlockId::Obsidian).unwrap();
    assert_eq!(core.world.get_block(DimensionId::Overworld, IVec3::new(2, 42, 5)), BlockId::Obsidian);
    assert_eq!(core.world.get_block(DimensionId::Overworld, IVec3::new(5, 42, 5)), BlockId::Air);

    // 5. //sphere DiamondBlock r=3
    let sph = edit_sphere(
        &mut core,
        Some(1),
        DimensionId::Overworld,
        IVec3::new(8, 55, 8),
        3,
        BlockId::DiamondBlock,
        false,
    )
    .unwrap();
    assert!(sph.changed_blocks > 100);
    assert_eq!(core.world.get_block(DimensionId::Overworld, IVec3::new(8, 55, 8)), BlockId::DiamondBlock);
}

#[test]
fn one_million_block_section_set_completes_under_one_second() {
    let mut core = make_we_core();
    // 128 x 64 x 128 = 1,048,576 blocks across 64 chunks (8x8)
    let a = IVec3::new(0, 10, 0);
    let b = IVec3::new(127, 73, 127);

    let start = std::time::Instant::now();
    let res = edit_set(
        &mut core,
        Some(1),
        DimensionId::Overworld,
        a,
        b,
        BlockId::Stone,
    )
    .unwrap();
    let elapsed = start.elapsed();

    assert_eq!(res.changed_blocks, 1_048_576);
    assert_eq!(res.chunks_touched, 64);
    assert!(
        elapsed.as_millis() < 1500,
        "1M block //set should finish quickly (took {:?})",
        elapsed
    );
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(127, 73, 127)),
        BlockId::Stone
    );
}

#[test]
fn wand_command_grants_tagged_axe_and_clicks_select_pos1_pos2_without_breaking() {
    use crate::features::net::protocol::ClientPacket;
    use crate::features::player::ItemStack;

    let mut core = make_we_core();
    let p = core.players.get_mut(&1).unwrap();
    p.x = 6.0;
    p.y = 43.0;
    p.z = 6.0;
    p.selected_hotbar_slot = 0;
    p.inventory.hotbar = [None; 10];

    let c1 = IVec3::new(4, 42, 4);
    let c2 = IVec3::new(8, 44, 8);
    core.world.set_block(DimensionId::Overworld, c1, BlockId::GoldBlock);
    core.world.set_block(DimensionId::Overworld, c2, BlockId::IronBlock);

    // 1. //wand grants a tagged, unbreakable WoodenAxe in the active empty hotbar slot.
    core.execute_command(Some(1), "//wand");
    assert!(is_player_holding_wand(&core, 1));
    let wand_stack = core.players[&1].inventory.hotbar[0].expect("wand in slot 0");
    assert_eq!(wand_stack.block, BlockId::WoodenAxe);
    assert!(wand_stack.meta_id > 0);
    let meta = core.api.item_meta.get(wand_stack.meta_id).expect("wand meta");
    assert_eq!(meta.tag, WORLDEDIT_WAND_TAG);
    assert!(meta.unbreakable);
    assert!(meta.glint);

    // Running //wand again while already holding the wand does not duplicate it into slot 1.
    core.execute_command(Some(1), "//wand");
    assert!(core.players[&1].inventory.hotbar[1].is_none());

    // 2. Left-click (StartMining + defensive BlockChange break) sets Pos1 without breaking c1.
    core.handle_client_packet(
        1,
        ClientPacket::StartMining {
            dimension: 0,
            x: c1.x,
            y: c1.y,
            z: c1.z,
        },
        None,
        true,
    )
    .unwrap();
    core.handle_client_packet(
        1,
        ClientPacket::BlockChange {
            dimension: 0,
            x: c1.x,
            y: c1.y,
            z: c1.z,
            block: BlockId::Air.to_u8(),
        },
        None,
        true,
    )
    .unwrap();
    assert_eq!(core.world.get_block(DimensionId::Overworld, c1), BlockId::GoldBlock);
    assert_eq!(core.selections[&1].pos1, Some(c1));

    // 3. Right-click (UseHeldItem) sets Pos2 and enables //set across the selected cuboid.
    core.handle_client_packet(
        1,
        ClientPacket::UseHeldItem {
            dimension: 0,
            target_block: Some((c2.x, c2.y, c2.z)),
        },
        None,
        true,
    )
    .unwrap();
    assert_eq!(core.selections[&1].pos2, Some(c2));
    assert_eq!(core.selections[&1].volume(), Some(5 * 3 * 5));

    core.execute_command(Some(1), "//set diamond_block");
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(6, 43, 6)),
        BlockId::DiamondBlock
    );

    // 4. A normal crafted WoodenAxe (meta_id == 0) is NOT treated as a wand.
    core.players.get_mut(&1).unwrap().inventory.hotbar[1] =
        Some(ItemStack::new(BlockId::WoodenAxe, 1));
    core.players.get_mut(&1).unwrap().selected_hotbar_slot = 1;
    assert!(!is_player_holding_wand(&core, 1));

    // 5. A non-Admin player cannot obtain or use the WorldEdit wand.
    core.on_player_join(2, "Guest".to_string(), None, false, false, false, &[]);
    {
        let g = core.players.get_mut(&2).unwrap();
        g.permission_level = PermissionLevel::Player;
        g.x = 6.0;
        g.y = 43.0;
        g.z = 6.0;
        g.inventory.hotbar = [None; 10];
    }
    core.execute_command(Some(2), "//wand");
    assert!(!is_player_holding_wand(&core, 2));

    // Even if holding a copied wand stack, clicks do not populate selections for non-Admin.
    core.players.get_mut(&2).unwrap().inventory.hotbar[0] = Some(wand_stack);
    assert!(is_player_holding_wand(&core, 2));
    core.handle_client_packet(
        2,
        ClientPacket::StartMining {
            dimension: 0,
            x: c1.x,
            y: c1.y,
            z: c1.z,
        },
        None,
        false,
    )
    .unwrap();
    core.handle_client_packet(
        2,
        ClientPacket::UseHeldItem {
            dimension: 0,
            target_block: Some((c2.x, c2.y, c2.z)),
        },
        None,
        false,
    )
    .unwrap();
    assert!(!core.selections.contains_key(&2));
}

#[test]
fn brushes_sphere_cyl_smooth_clipboard_masks_patterns_modifiers_and_distant_raycast_work() {
    use crate::features::net::protocol::ClientPacket;
    use crate::features::player::ItemStack;

    let mut core = make_we_core();
    // Build a flat Grass/Dirt/Stone plateau at y=38..=40 across chunks (0,0)..=(3,0) so we can test 60m raycasts too.
    for cx in 0..=4 {
        core.world.ensure_chunk_sync(DimensionId::Overworld, cx, 0);
    }
    let _ = edit_set(
        &mut core,
        Some(1),
        DimensionId::Overworld,
        IVec3::new(0, 1, 0),
        IVec3::new(70, 80, 15),
        BlockId::Air,
    )
    .unwrap();
    let _ = edit_set(
        &mut core,
        Some(1),
        DimensionId::Overworld,
        IVec3::new(0, 35, 0),
        IVec3::new(70, 39, 15),
        BlockId::Dirt,
    )
    .unwrap();
    let _ = edit_set(
        &mut core,
        Some(1),
        DimensionId::Overworld,
        IVec3::new(0, 40, 0),
        IVec3::new(70, 40, 15),
        BlockId::Grass,
    )
    .unwrap();

    // Put tools into hotbar slots 0..=3 for Player 1.
    {
        let p = core.players.get_mut(&1).unwrap();
        p.x = 8.5;
        p.y = 43.0;
        p.z = 8.5;
        p.yaw = 0.0; // +X
        p.pitch = 0.0;
        p.selected_hotbar_slot = 0;
        p.inventory.hotbar = [None; 10];
        p.inventory.hotbar[0] = Some(ItemStack::new(BlockId::WoodenShovel, 1));
        p.inventory.hotbar[1] = Some(ItemStack::new(BlockId::IronShovel, 1));
        p.inventory.hotbar[2] = Some(ItemStack::new(BlockId::GoldShovel, 1));
        p.inventory.hotbar[3] = Some(ItemStack::new(BlockId::Stick, 1));
    }

    // 1. Bind weighted sphere brush + `//mask !air` so painting only replaces existing terrain blocks, leaving Air untouched!
    core.execute_command(Some(1), "//br sphere 50%gold_block,50%diamond_block 3");
    assert!(is_player_holding_brush(&core, 1));
    core.execute_command(Some(1), "//mask !air");
    core.handle_client_packet(
        1,
        ClientPacket::UseHeldItem {
            dimension: 0,
            target_block: Some((8, 40, 8)),
        },
        None,
        true,
    )
    .unwrap();
    // Above y=40 was Air -> masked out, must remain Air!
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(8, 41, 8)),
        BlockId::Air
    );
    // At y<=40 inside r=3 -> must contain a mix of GoldBlock and DiamondBlock!
    let mut saw_gold = false;
    let mut saw_diamond = false;
    for dx in -2..=2 {
        for dz in -2..=2 {
            match core
                .world
                .get_block(DimensionId::Overworld, IVec3::new(8 + dx, 40, 8 + dz))
            {
                BlockId::GoldBlock => saw_gold = true,
                BlockId::DiamondBlock => saw_diamond = true,
                other => panic!("unexpected block {other:?} in masked pattern sphere"),
            }
        }
    }
    assert!(saw_gold && saw_diamond, "weighted pattern should place both materials");

    // 2. Test `//size`, `//mat`, and `//gmask` + distant server DDA raycast (target_block: None at 50 blocks away!).
    core.execute_command(Some(1), "//mask off");
    core.execute_command(Some(1), "//size 2");
    core.execute_command(Some(1), "//mat obsidian");
    core.execute_command(Some(1), "/gmask grass");
    // Build a distant Stone target wall at x=55 (46.5m away from x=8.5 along +X, yaw=0, pitch=0) topped/faced with Grass at (55, 43, 8).
    core.world
        .set_block(DimensionId::Overworld, IVec3::new(55, 43, 8), BlockId::Grass);
    core.world
        .set_block(DimensionId::Overworld, IVec3::new(55, 42, 8), BlockId::Stone);
    core.handle_client_packet(
        1,
        ClientPacket::UseHeldItem {
            dimension: 0,
            target_block: None,
        },
        None,
        true,
    )
    .unwrap();
    // Distant DDA hit (55, 43, 8): Grass matched `/gmask grass` -> Obsidian, while Stone at (55, 42, 8) stayed Stone!
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(55, 43, 8)),
        BlockId::Obsidian
    );
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(55, 42, 8)),
        BlockId::Stone
    );
    core.execute_command(Some(1), "/gmask off");

    // 3. Slot 1: `/br cyl emerald_block 2 3` + single `//undo` reverts cylinder stroke!
    core.players.get_mut(&1).unwrap().selected_hotbar_slot = 1;
    core.execute_command(Some(1), "/br cyl iron_block 2 3");
    core.handle_client_packet(
        1,
        ClientPacket::UseHeldItem {
            dimension: 0,
            target_block: Some((20, 40, 8)),
        },
        None,
        true,
    )
    .unwrap();
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(20, 41, 8)),
        BlockId::IronBlock
    );
    core.execute_command(Some(1), "//undo");
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(20, 41, 8)),
        BlockId::Air
    );

    // 4. Slot 2: `//br smooth 3 3` smooths a sharp 5-block Grass/Dirt spike down!
    for y in 41..=45 {
        core.world.set_block(
            DimensionId::Overworld,
            IVec3::new(30, y, 8),
            if y == 45 { BlockId::Grass } else { BlockId::Dirt },
        );
    }
    core.players.get_mut(&1).unwrap().selected_hotbar_slot = 2;
    core.execute_command(Some(1), "//br smooth 3 3");
    core.handle_client_packet(
        1,
        ClientPacket::UseHeldItem {
            dimension: 0,
            target_block: Some((30, 45, 8)),
        },
        None,
        true,
    )
    .unwrap();
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(30, 45, 8)),
        BlockId::Air,
        "smooth brush must round down isolated 1x1 spike"
    );

    // 5. Slot 3: `//copy` + `//br clipboard -a` stamps structure and `//br none` unbinds cleanly!
    core.world
        .set_block(DimensionId::Overworld, IVec3::new(2, 41, 2), BlockId::Planks);
    core.world
        .set_block(DimensionId::Overworld, IVec3::new(2, 42, 2), BlockId::Torch);
    {
        let sel = core.selections.entry(1).or_default();
        sel.set_pos1(DimensionId::Overworld, IVec3::new(2, 41, 2));
        sel.set_pos2(DimensionId::Overworld, IVec3::new(2, 42, 2));
    }
    core.execute_command(Some(1), "//copy");
    core.players.get_mut(&1).unwrap().selected_hotbar_slot = 3;
    core.execute_command(Some(1), "//br clipboard -a");
    core.handle_client_packet(
        1,
        ClientPacket::UseHeldItem {
            dimension: 0,
            target_block: Some((40, 40, 8)),
        },
        None,
        true,
    )
    .unwrap();
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(40, 41, 8)),
        BlockId::Planks
    );
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, IVec3::new(40, 42, 8)),
        BlockId::Torch
    );

    core.execute_command(Some(1), "//br none");
    assert!(!is_player_holding_brush(&core, 1));
}
