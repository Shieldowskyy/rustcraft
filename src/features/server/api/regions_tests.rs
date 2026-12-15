//! Testy jednostkowe Fazy 4 (WorldGuard): priorytety, dziedziczenie po rodzicu z ochroną przed cyklem,
//! `__global__`, właściciele/członkowie, flagi `tnt`/`fluid-flow`, zapis `regions.bin` oraz indeks 1000 regionów.

use crate::core::coords::WorldPos;
use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::DimensionId;

use super::regions::{Region, RegionManager};
use super::types::{OwnerId, RegionFlags, RegionShape};
use crate::features::server::{
    BlockActor, BlockChangeOutcome, ChangeCause, OpsStore, PermissionLevel, ServerCore,
    ServerCoreConfig, WorldPersistence, WORLD_ID_OVERWORLD,
};

#[test]
fn region_priorities_parent_inheritance_and_global_fallback_resolve_correctly() {
    let mut mgr = RegionManager::new();
    mgr.global_mut(DimensionId::Overworld).flags.pvp = Some(true);
    mgr.global_mut(DimensionId::Overworld).flags.tnt = Some(false);

    let mut city = Region::new(
        "city",
        OwnerId::CORE,
        DimensionId::Overworld,
        RegionShape::aabb(IVec3::new(0, 0, 0), IVec3::new(63, 127, 63)),
        RegionFlags {
            build: Some(false),
            pvp: Some(false),
            ..RegionFlags::default()
        },
    );
    city.priority = 10;
    mgr.define(city);

    let mut arena = Region::new(
        "arena",
        OwnerId::CORE,
        DimensionId::Overworld,
        RegionShape::aabb(IVec3::new(10, 0, 10), IVec3::new(30, 127, 30)),
        RegionFlags {
            pvp: Some(true), // higher priority overrides city pvp=false
            ..RegionFlags::default()
        },
    );
    arena.priority = 20;
    arena.parent = Some("city".to_string());
    mgr.define(arena);

    let inside_arena = mgr.effective_flags_at_block(DimensionId::Overworld, IVec3::new(15, 50, 15));
    assert_eq!(inside_arena.pvp, Some(true), "higher priority arena must override city pvp");
    assert_eq!(inside_arena.build, Some(false), "unset build flag must inherit from parent city");
    assert_eq!(inside_arena.tnt, Some(false), "unset tnt flag must fall back to __global__");

    let outside_all = mgr.effective_flags_at_block(DimensionId::Overworld, IVec3::new(200, 50, 200));
    assert_eq!(outside_all.pvp, Some(true));
    assert_eq!(outside_all.tnt, Some(false));
    assert_eq!(outside_all.build, None);
}

#[test]
fn region_owners_bypass_build_veto_while_tnt_and_fluid_flags_veto_in_block_change_bus() {
    let mut cfg = ServerCoreConfig::default();
    cfg.spawn_protection = 0;
    let mut core = ServerCore::new(
        cfg,
        OpsStore::memory(PermissionLevel::Owner),
        WorldPersistence::Memory,
    );
    core.world.ensure_chunk_sync(DimensionId::Overworld, 0, 0);
    core.on_player_join(1, "PlotOwner".to_string(), None, false, true, false, &[]);
    core.on_player_join(2, "Outsider".to_string(), None, false, true, false, &[]);

    let pos = IVec3::new(5, 70, 5);
    core.world
        .set_block(DimensionId::Overworld, pos, BlockId::Stone);

    let mut plot = Region::new(
        "plot1",
        OwnerId::CORE,
        DimensionId::Overworld,
        RegionShape::aabb(IVec3::new(0, 0, 0), IVec3::new(15, 127, 15)),
        RegionFlags {
            build: Some(false),
            break_blocks: Some(false),
            tnt: Some(false),
            fluid_flow: Some(false),
            ..RegionFlags::default()
        },
    );
    plot.owners.insert("plotowner".to_string());
    core.api.regions.define(plot);

    // Outsider is vetoed
    assert_eq!(
        core.apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos(pos),
            BlockId::Air,
            0,
            BlockActor::Player(2),
            ChangeCause::Break,
        ),
        BlockChangeOutcome::Vetoed
    );
    // TNT explosion is vetoed
    assert_eq!(
        core.apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos(pos),
            BlockId::Air,
            0,
            BlockActor::Environment,
            ChangeCause::Explosion,
        ),
        BlockChangeOutcome::Vetoed
    );
    // Fluid flow is vetoed
    assert_eq!(
        core.apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos(pos),
            BlockId::Water,
            0,
            BlockActor::Environment,
            ChangeCause::Fluid,
        ),
        BlockChangeOutcome::Vetoed
    );
    // Owner is allowed
    assert!(core
        .apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos(pos),
            BlockId::DiamondBlock,
            0,
            BlockActor::Player(1),
            ChangeCause::Place,
        )
        .is_applied());
}

#[test]
fn regions_bin_binary_codec_roundtrips_and_scales_to_1000_regions() {
    let mut mgr = RegionManager::new();
    mgr.global_mut(DimensionId::Overworld).flags.tnt = Some(false);
    for i in 0..1000i32 {
        let bx = (i % 50) * 16;
        let bz = (i / 50) * 16;
        let mut r = Region::new(
            format!("plot_{i}"),
            OwnerId::CORE,
            DimensionId::Overworld,
            RegionShape::aabb(IVec3::new(bx, 0, bz), IVec3::new(bx + 15, 127, bz + 15)),
            RegionFlags {
                build: Some(false),
                ..RegionFlags::default()
            },
        );
        r.priority = i % 5;
        r.members.insert(format!("user_{i}"));
        mgr.define(r);
    }

    let bytes = mgr.encode_persistent_bytes();
    let mut restored = RegionManager::new();
    let count = restored.load_persistent_bytes(&bytes).unwrap();
    assert_eq!(count, 1001); // 1000 plots + __global__
    assert!(!restored.dirty);
    assert_eq!(
        restored.regions_at_block(DimensionId::Overworld, IVec3::new(32 + 5, 50, 16 + 5)),
        vec!["plot_52".to_string()]
    );
    assert!(restored.is_member_or_owner_at_block(
        DimensionId::Overworld,
        IVec3::new(32 + 5, 50, 16 + 5),
        "user_52"
    ));
}
