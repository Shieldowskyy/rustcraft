//! Testy jednostkowe Fazy 0 (`BlockChangeBus`): emisja zmian dla gracza, TNT, płynów, skryptów Lua,
//! bramki veto regionów oraz zliczania statystyk edycji gracza na `ServerChunk`.

use std::sync::{Arc, Mutex};

use crate::core::coords::WorldPos;
use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::net::protocol::ClientPacket;
use crate::features::world::DimensionId;

use super::api::{OwnerId, RegionFlags};
use super::block_change::{BlockActor, BlockChange, BlockChangeOutcome, ChangeCause};
use super::core::{ServerCore, ServerCoreConfig};
use super::permissions::{OpsStore, PermissionLevel};
use super::persistence::WorldPersistence;
use super::sim_fluids::schedule_fluid_and_neighbors;
use super::simulation::{explode, tick_simulation};
use super::worlds::WORLD_ID_OVERWORLD;

fn make_test_core() -> ServerCore {
    let mut cfg = ServerCoreConfig::default();
    cfg.spawn_protection = 0;
    cfg.default_gamemode = 1; // Creative for direct placement/breaking packets
    let mut core = ServerCore::new(
        cfg,
        OpsStore::memory(PermissionLevel::Owner),
        WorldPersistence::Memory,
    );
    core.world.ensure_chunk_sync(DimensionId::Overworld, 0, 0);
    core
}

#[test]
fn player_place_and_break_emit_exact_block_changes_and_track_chunk_edits() {
    let mut core = make_test_core();
    let captured: Arc<Mutex<Vec<(BlockChange, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured);
    core.block_changes.subscribe(move |ch, name| {
        cap_clone.lock().unwrap().push((*ch, name.to_string()));
    });

    core.on_player_join(1, "BuilderBob".to_string(), None, false, true, false, &[]);
    core.world
        .set_block(DimensionId::Overworld, IVec3::new(8, 70, 8), BlockId::Air);
    core.block_changes.clear_recent();
    captured.lock().unwrap().clear();

    // Place GoldBlock at (8, 70, 8)
    core.handle_client_packet(
        1,
        ClientPacket::BlockChange {
            x: 8,
            y: 70,
            z: 8,
            block: BlockId::GoldBlock.to_u8(),
            dimension: DimensionId::Overworld.to_u8(),
        },
        None,
        true,
    )
    .unwrap();
    // Break GoldBlock at (8, 70, 8)
    core.handle_client_packet(
        1,
        ClientPacket::BlockChange {
            x: 8,
            y: 70,
            z: 8,
            block: BlockId::Air.to_u8(),
            dimension: DimensionId::Overworld.to_u8(),
        },
        None,
        true,
    )
    .unwrap();

    let events = captured.lock().unwrap();
    assert_eq!(events.len(), 2);

    assert_eq!(events[0].0.actor, BlockActor::Player(1));
    assert_eq!(events[0].1, "BuilderBob");
    assert_eq!(events[0].0.cause, ChangeCause::Place);
    assert_eq!(events[0].0.old_block, BlockId::Air);
    assert_eq!(events[0].0.new_block, BlockId::GoldBlock);

    assert_eq!(events[1].0.actor, BlockActor::Player(1));
    assert_eq!(events[1].1, "BuilderBob");
    assert_eq!(events[1].0.cause, ChangeCause::Break);
    assert_eq!(events[1].0.old_block, BlockId::GoldBlock);
    assert_eq!(events[1].0.new_block, BlockId::Air);

    let sc = core
        .world
        .dim_map(DimensionId::Overworld)
        .get(&(0, 0))
        .unwrap();
    assert_eq!(sc.meta.player_edit_count, 2);
}

#[test]
fn region_veto_blocks_player_but_allows_scripts_and_records_veto_count() {
    let mut core = make_test_core();
    core.on_player_join(1, "Griefer".to_string(), None, false, true, false, &[]);
    let pos = IVec3::new(5, 75, 5);
    core.world
        .set_block(DimensionId::Overworld, pos, BlockId::Stone);

    core.api.regions.define_box(
        OwnerId::CORE,
        "spawn_box".to_string(),
        DimensionId::Overworld,
        IVec3::new(0, 0, 0),
        IVec3::new(15, 127, 15),
        RegionFlags {
            build: Some(false),
            break_blocks: Some(false),
            ..RegionFlags::default()
        },
    );

    let res = core.apply_block_change(
        WORLD_ID_OVERWORLD,
        WorldPos(pos),
        BlockId::Air,
        0,
        BlockActor::Player(1),
        ChangeCause::Break,
    );
    assert_eq!(res, BlockChangeOutcome::Vetoed);
    assert_eq!(core.block_changes.total_vetoed, 1);
    assert_eq!(
        core.world.get_block(DimensionId::Overworld, pos),
        BlockId::Stone
    );

    // Script actor bypasses player build/break flags
    let script_owner = OwnerId(42);
    core.block_changes
        .register_script_owner(script_owner, "arena_reset");
    assert!(core.set_block_in_world_by(
        WORLD_ID_OVERWORLD,
        pos,
        BlockId::DiamondBlock,
        0,
        BlockActor::Script(script_owner),
        ChangeCause::Script,
    ));
    let last = core.block_changes.recent_changes().back().unwrap();
    assert_eq!(last.cause, ChangeCause::Script);
    assert_eq!(
        core.block_changes.actor_name(last.actor_id),
        "#script:arena_reset"
    );
}

#[test]
fn explosion_and_fluid_flow_emit_environment_changes_without_marking_player_edit() {
    let mut core = make_test_core();
    for x in 4..=8 {
        for y in 68..=74 {
            for z in 4..=8 {
                core.world
                    .set_block(DimensionId::Overworld, IVec3::new(x, y, z), BlockId::Air);
            }
        }
    }
    let dirt_pos = IVec3::new(6, 70, 6);
    core.world
        .set_block(DimensionId::Overworld, dirt_pos, BlockId::Dirt);
    core.block_changes.clear_recent();

    explode(&mut core, DimensionId::Overworld, dirt_pos, 2.0);
    assert!(core
        .block_changes
        .recent_changes()
        .iter()
        .any(|c| c.pos == WorldPos(dirt_pos)
            && c.cause == ChangeCause::Explosion
            && c.old_block == BlockId::Dirt
            && c.new_block == BlockId::Air));

    let water_src = IVec3::new(6, 72, 6);
    core.apply_dim_block(
        DimensionId::Overworld,
        water_src,
        BlockId::Water,
        BlockActor::Console,
        ChangeCause::Fluid,
    );
    schedule_fluid_and_neighbors(&mut core, DimensionId::Overworld, water_src);
    for _ in 0..8 {
        tick_simulation(&mut core, 0.05);
    }

    assert!(core
        .block_changes
        .recent_changes()
        .iter()
        .any(|c| c.pos == WorldPos::new(6, 71, 6)
            && c.cause == ChangeCause::Fluid
            && c.actor == BlockActor::Environment
            && c.new_block == BlockId::Water));

    let sc = core
        .world
        .dim_map(DimensionId::Overworld)
        .get(&(0, 0))
        .unwrap();
    assert_eq!(sc.meta.player_edit_count, 0);
}
