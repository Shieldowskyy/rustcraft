//! Testy jednostkowe Fazy 6: automatyczna konwersja starych sejwów `RUSTCRAFT11` (`.bin`) do formatu
//! katalogowego `.rcr` przy pierwszym wczytaniu, `get_save_metadata`, inkrementalny zapis sesji i `delete_save`.

use crate::core::coords::WorldPos;
use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;
use crate::features::net::protocol::InventorySnapshot;
use crate::features::player::{Camera, GameMode, ItemStack, Player};
use crate::features::world::{
    delete_save, get_save_metadata, save_path, save_slot_dir, slot_has_region_meta, ChestData,
    Chunk, DimensionId, World, WorldGeneratorType,
};

use super::block_change::{BlockActor, ChangeCause};
use super::local_session::LocalServerSession;
use super::slot_store::{load_or_convert_slot_world, save_local_session_slot};
use super::worlds::WORLD_ID_OVERWORLD;

fn empty_inv() -> InventorySnapshot {
    InventorySnapshot {
        selected_hotbar_slot: 0,
        hotbar: [None; 10],
        main: [None; 27],
        armor: [None; 4],
        offhand: None,
        cursor: None,
    }
}

#[test]
fn legacy_rustcraft11_bin_auto_converts_to_rcr_slot_on_load_and_saves_incrementally() {
    let slot = 97u8; // dedicated test slot so we never collide with user saves 1..10
    let _ = delete_save(slot);

    // 1. Build a legacy RUSTCRAFT11 .bin save with Overworld + Rether blocks, a chest, and player inventory
    let mut legacy = World::new_client(DimensionId::Overworld);
    legacy.seed = 424242;
    legacy.name = "LegacyConvertTest".to_string();
    legacy.gamemode = GameMode::Survival;
    legacy.generator_type = WorldGeneratorType::Superflat;
    legacy.is_remote_world = false;
    legacy.player_position = Vec3::new(8.5, 40.0, 8.5);
    let mut ow_chunk = Chunk::generate_for_dimension(
        0,
        0,
        424242,
        WorldGeneratorType::Superflat,
        DimensionId::Overworld,
    );
    ow_chunk.set_local(4, 30, 4, BlockId::DiamondBlock);
    legacy.chunks.insert((0, 0), ow_chunk);

    let mut re_chunk = Chunk::generate_for_dimension(
        0,
        0,
        424242,
        WorldGeneratorType::Superflat,
        DimensionId::Rether,
    );
    re_chunk.set_local(3, 25, 3, BlockId::Glowstone);
    legacy.other_dim.chunks.insert((0, 0), re_chunk);

    let mut chest = ChestData::new();
    chest.items[0] = Some(ItemStack::new(BlockId::Emerald, 7));
    legacy.chests.insert(IVec3::new(5, 30, 5), chest);

    let mut p = Player::new_with_gamemode(GameMode::Survival);
    p.inventory.hotbar[0] = Some(ItemStack::new(BlockId::GoldBlock, 16));
    legacy.saved_player = Some(p.save_state());

    let legacy_file = save_path(slot);
    legacy.save(&legacy_file).unwrap();
    assert!(std::path::Path::new(&legacy_file).exists());
    assert!(!slot_has_region_meta(slot));

    // 2. Loading slot automatically converts .bin -> saves/slot_97/*.rcr + slot_meta.bin and removes .bin
    let converted_header = load_or_convert_slot_world(slot).unwrap();
    assert!(slot_has_region_meta(slot));
    assert!(
        !std::path::Path::new(&legacy_file).exists(),
        "legacy .bin must be removed after atomic conversion"
    );
    assert_eq!(converted_header.name, "LegacyConvertTest");
    assert_eq!(converted_header.seed, 424242);
    assert_eq!(
        converted_header.saved_player.as_ref().unwrap().hotbar[0]
            .unwrap()
            .block,
        BlockId::GoldBlock
    );

    // 3. Save menu metadata reads the converted .rcr slot cleanly
    let meta = get_save_metadata(slot);
    assert!(meta.exists);
    assert_eq!(meta.name, "LegacyConvertTest");
    assert_eq!(meta.chunk_count, 2);
    assert!(meta.file_size_bytes > 0);

    // 4. LocalServerSession opens the .rcr slot directly and loads blocks & chests on demand
    let (mut session, mut thin_world) = LocalServerSession::from_world(
        slot,
        converted_header,
        Vec3::new(8.5, 40.0, 8.5),
        "Tester".to_string(),
        4,
        empty_inv(),
    );
    session.core.world.ensure_chunk_sync(DimensionId::Overworld, 0, 0);
    session.core.world.ensure_chunk_sync(DimensionId::Rether, 0, 0);
    assert_eq!(
        session
            .core
            .world
            .get_block(DimensionId::Overworld, IVec3::new(4, 30, 4)),
        BlockId::DiamondBlock
    );
    assert_eq!(
        session
            .core
            .world
            .get_block(DimensionId::Rether, IVec3::new(3, 25, 3)),
        BlockId::Glowstone
    );
    assert_eq!(
        session.core.sim.chests[&(DimensionId::Overworld, IVec3::new(5, 30, 5))].items[0]
            .unwrap()
            .count,
        7
    );

    // 5. Incremental edit + save_local_session_slot persists directly to .rcr without creating a .bin file
    assert!(session
        .core
        .apply_block_change(
            WORLD_ID_OVERWORLD,
            WorldPos::new(6, 30, 6),
            BlockId::Obsidian,
            0,
            BlockActor::Player(session.local_player_id),
            ChangeCause::Place,
        )
        .is_applied());
    let cam = Camera::new(Vec3::new(10.5, 42.0, 10.5));
    save_local_session_slot(&mut session, &mut thin_world, &cam, &p, slot, None).unwrap();
    drop(session);
    assert!(!std::path::Path::new(&legacy_file).exists());

    // 6. Re-open slot and verify incremental edit + updated camera position survived
    let reloaded = load_or_convert_slot_world(slot).unwrap();
    assert_eq!(reloaded.player_position, Vec3::new(10.5, 42.0, 10.5));
    let (mut session2, _) = LocalServerSession::from_world(
        slot,
        reloaded,
        Vec3::new(10.5, 42.0, 10.5),
        "Tester".to_string(),
        4,
        empty_inv(),
    );
    session2.core.world.ensure_chunk_sync(DimensionId::Overworld, 0, 0);
    assert_eq!(
        session2
            .core
            .world
            .get_block(DimensionId::Overworld, IVec3::new(6, 30, 6)),
        BlockId::Obsidian
    );
    drop(session2);

    // 7. delete_save removes the entire slot directory
    delete_save(slot).unwrap();
    assert!(!save_slot_dir(slot).exists());
    assert!(!get_save_metadata(slot).exists);
}
