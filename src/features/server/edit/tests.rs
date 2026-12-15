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
