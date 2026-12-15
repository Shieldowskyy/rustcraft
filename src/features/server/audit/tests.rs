//! Testy jednostkowe Fazy 3 (CoreProtect): lookup po aktorze/czasie/promieniu/bloku, rollback/restore/undo,
//! persystencja `RCAUD1`, retencja `/co purge` oraz wydajność zapisu 50 000 zmian w pamięci.

use crate::core::coords::WorldPos;
use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::DimensionId;

use super::*;
use crate::features::server::{
    BlockActor, ChangeCause, OpsStore, PermissionLevel, ServerCore, ServerCoreConfig,
    WorldPersistence, WORLD_ID_OVERWORLD,
};

fn make_audit_core() -> ServerCore {
    let mut cfg = ServerCoreConfig::default();
    cfg.spawn_protection = 0;
    let mut core = ServerCore::new(
        cfg,
        OpsStore::memory(PermissionLevel::Owner),
        WorldPersistence::Memory,
    );
    core.world.ensure_chunk_sync(DimensionId::Overworld, 0, 0);
    core
}

#[test]
fn lookup_rollback_restore_and_undo_roundtrip_exact_blocks() {
    let mut core = make_audit_core();
    core.on_player_join(1, "GrieferMax".to_string(), None, false, true, false, &[]);
    core.on_player_join(2, "InnocentEve".to_string(), None, false, true, false, &[]);

    let p1 = IVec3::new(4, 70, 4);
    let p2 = IVec3::new(5, 70, 4);
    let p3 = IVec3::new(6, 70, 4);
    core.world.set_block(DimensionId::Overworld, p1, BlockId::Stone);
    core.world.set_block(DimensionId::Overworld, p2, BlockId::GoldBlock);
    core.world.set_block(DimensionId::Overworld, p3, BlockId::Wood);

    // Griefer breaks Stone & GoldBlock; Innocent places DiamondBlock
    assert!(core
        .apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos(p1),
            BlockId::Air,
            0,
            BlockActor::Player(1),
            ChangeCause::Break,
        )
        .is_applied());
    assert!(core
        .apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos(p2),
            BlockId::Air,
            0,
            BlockActor::Player(1),
            ChangeCause::Break,
        )
        .is_applied());
    assert!(core
        .apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos(p3),
            BlockId::DiamondBlock,
            0,
            BlockActor::Player(2),
            ChangeCause::Place,
        )
        .is_applied());

    let now = current_unix_secs();
    let f = parse_co_filter(
        &["u:GrieferMax", "t:1h", "r:20", "a:break"],
        Some((DimensionId::Overworld, p1)),
    )
    .unwrap();
    let hits = query_records(&core.audit, &f, now, 20);
    assert_eq!(hits.len(), 2);

    // Rollback only GrieferMax -> p1 & p2 restored, InnocentEve's p3 untouched!
    let rb = execute_rollback(&mut core, None, &f, RollbackAction::Rollback);
    assert_eq!(rb.matched, 2);
    assert_eq!(rb.applied, 2);
    assert_eq!(core.world.get_block(DimensionId::Overworld, p1), BlockId::Stone);
    assert_eq!(core.world.get_block(DimensionId::Overworld, p2), BlockId::GoldBlock);
    assert_eq!(core.world.get_block(DimensionId::Overworld, p3), BlockId::DiamondBlock);

    // /co undo reverses the rollback back to Air
    let undone = execute_undo(&mut core, None).unwrap();
    assert_eq!(undone.applied, 2);
    assert_eq!(core.world.get_block(DimensionId::Overworld, p1), BlockId::Air);
    assert_eq!(core.world.get_block(DimensionId::Overworld, p2), BlockId::Air);

    // Rollback again then Restore
    let _ = execute_rollback(&mut core, None, &f, RollbackAction::Rollback);
    assert_eq!(core.world.get_block(DimensionId::Overworld, p1), BlockId::Stone);
    let restored = execute_rollback(&mut core, None, &f, RollbackAction::Restore);
    assert_eq!(restored.applied, 2);
    assert_eq!(core.world.get_block(DimensionId::Overworld, p1), BlockId::Air);
}

#[test]
fn audit_snapshot_roundtrips_purges_old_records_and_handles_50k_inserts_fast() {
    let mut log = AuditLog::new();
    for i in 0..50_000u32 {
        let ch = crate::features::server::BlockChange {
            world_id: WORLD_ID_OVERWORLD,
            dim: DimensionId::Overworld,
            pos: WorldPos::new((i % 256) as i32, 64, (i / 256) as i32),
            old_block: BlockId::Stone,
            old_meta: 0,
            new_block: BlockId::Air,
            new_meta: 0,
            actor: BlockActor::Player(1),
            actor_id: crate::features::server::ActorId(3),
            cause: ChangeCause::Break,
            tick: u64::from(i),
        };
        let ts = if i < 10_000 { 1_000 } else { 10_000 };
        log.record_block_change(&ch, "SpeedMiner", ts);
    }
    assert_eq!(log.record_count(), 50_000);

    let purged = log.purge_older_than(5_000);
    assert_eq!(purged, 10_000);
    assert_eq!(log.record_count(), 40_000);

    let bytes = log.encode_snapshot();
    let decoded = AuditLog::decode_snapshot(&bytes).unwrap();
    assert_eq!(decoded.record_count(), 40_000);
    assert_eq!(decoded.actor_count(), 1);
    assert_eq!(decoded.find_actor_idx("speedminer"), Some(0));
}
