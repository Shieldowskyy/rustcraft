//! Obsługa katalogowych sejwów Singleplayer `.rcr` (`saves/slot_<N>/`) oraz automatyczna konwersja
//! starszych plików `RUSTCRAFT1..11` (`.bin`) przy pierwszym wczytaniu z gwarancją bezpieczeństwa przy awarii.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::player::{Camera, GameMode, Player};
use crate::features::world::region_file::{region_coords, ChunkFlags, ChunkMeta};
use crate::features::world::{
    count_region_chunks_in_dir, save_path, save_slot_dir, save_thumbnail, slot_has_region_meta,
    ChestData, DimensionId, FurnaceData, SlotMeta, WeatherType, World, WorldLoadStage,
};
use crate::platform::storage::{file_exists, remove_file};

use super::local_session::LocalServerSession;
use super::persistence::{LevelMeta, WorldPersistence};
use super::persistence_regions::RegionBatchEntry;
use super::portals::portal_link_to_entry;

/// Konwertuje wczytany świat `RUSTCRAFT1..11` do katalogu `saves/slot_<slot>/` w formacie `.rcr`.
/// Plik `slot_meta.bin` jest zapisywany na samym końcu jako atomowy znacznik zatwierdzenia konwersji.
pub fn convert_world_to_slot_dir(slot: u8, world: &mut World) -> Result<usize, String> {
    if slot == 0 {
        return Err("Cannot convert ephemeral slot 0".to_string());
    }
    let slot_dir = save_slot_dir(slot);
    let persistence = WorldPersistence::Directory(slot_dir.clone());
    let active_dim = world.active_dimension;
    let other_dim = world.other_dim.dimension;

    // Nałóż ewentualne historyczne `block_overrides` przed zapisem chunków do `.rcr`.
    for overrides in world.block_overrides.values() {
        for (&pos, &blk) in overrides {
            let (cx, cz, lx, lz) = World::world_to_chunk(pos.x, pos.z);
            if let Some(ch) = world.chunks.get_mut(&(cx, cz)) {
                ch.set_local(lx, pos.y, lz, BlockId::from_u8(blk));
            }
        }
    }
    for overrides in world.other_dim.block_overrides.values() {
        for (&pos, &blk) in overrides {
            let (cx, cz, lx, lz) = World::world_to_chunk(pos.x, pos.z);
            if let Some(ch) = world.other_dim.chunks.get_mut(&(cx, cz)) {
                ch.set_local(lx, pos.y, lz, BlockId::from_u8(blk));
            }
        }
    }

    let mut total_chunks = 0usize;
    for (dim, chunk_map) in [
        (active_dim, &world.chunks),
        (other_dim, &world.other_dim.chunks),
    ] {
        let mut by_region: HashMap<(i32, i32), Vec<RegionBatchEntry>> = HashMap::new();
        for (&(cx, cz), ch) in chunk_map {
            let mut meta = ChunkMeta::default();
            // DLACZEGO: W starym formacie nie było flagi `player_edited`, więc migrowane chunki
            // oznaczamy jako `PLAYER_EDITED`, aby późniejszy `/world trim --no-edits` nie skasował starych budowli.
            meta.flags.insert(ChunkFlags::PLAYER_EDITED);
            by_region
                .entry(region_coords(cx, cz))
                .or_default()
                .push(RegionBatchEntry {
                    cx,
                    cz,
                    blocks: Arc::clone(&ch.blocks),
                    biomes: Arc::clone(&ch.biomes),
                    fluid_meta: ch.fluid_meta.as_ref().map(Arc::clone),
                    precompressed: None,
                    meta,
                });
            total_chunks += 1;
        }
        for ((rx, rz), entries) in by_region {
            persistence.save_region_batch(dim, rx, rz, &entries)?;
        }
    }

    let spawn = world.world_spawn.unwrap_or(world.player_position);
    let weather_type = match world.weather.current_type {
        WeatherType::Clear => 0,
        WeatherType::Rain => 1,
        WeatherType::Thunder => 2,
    };
    persistence.save_level_meta(&LevelMeta {
        seed: world.seed,
        generator_type: world.generator_type,
        spawn_pos: (spawn.x, spawn.y, spawn.z),
        time_of_day: world.time_of_day,
        weather_type,
        weather_timer: world.weather.timer,
    })?;

    let mut chests: HashMap<(DimensionId, IVec3), ChestData> = HashMap::new();
    for (&pos, c) in &world.chests {
        chests.insert((active_dim, pos), c.clone());
    }
    for (&pos, c) in &world.other_dim.chests {
        chests.insert((other_dim, pos), c.clone());
    }
    let mut furnaces: HashMap<(DimensionId, IVec3), FurnaceData> = HashMap::new();
    for (&pos, f) in &world.furnaces {
        furnaces.insert((active_dim, pos), f.clone());
    }
    for (&pos, f) in &world.other_dim.furnaces {
        furnaces.insert((other_dim, pos), f.clone());
    }
    persistence.save_containers(&chests, &furnaces)?;
    persistence.save_entities(&world.saved_entities)?;

    let portal_entries: Vec<_> = world.portals.iter().map(portal_link_to_entry).collect();
    persistence.save_portals(world.next_portal_id.max(1), &portal_entries)?;

    let slot_meta = SlotMeta {
        seed: world.seed,
        gamemode: world.gamemode,
        generator_type: world.generator_type,
        name: world.name.clone(),
        active_dimension: world.active_dimension,
        player_position: world.player_position,
        world_spawn: world.world_spawn,
        time_of_day: world.time_of_day,
        weather_type: world.weather.current_type,
        weather_timer: world.weather.timer,
        chunk_count: total_chunks as u32,
        saved_player: world.saved_player.clone(),
    };
    slot_meta.write_to_slot(slot)?;
    Ok(total_chunks)
}

fn world_header_from_slot_meta(meta: SlotMeta) -> World {
    let mut w = World::new_client(meta.active_dimension);
    w.seed = meta.seed;
    w.name = meta.name;
    w.gamemode = meta.gamemode;
    w.generator_type = meta.generator_type;
    w.is_remote_world = false;
    w.player_position = meta.player_position;
    w.world_spawn = meta.world_spawn;
    w.time_of_day = meta.time_of_day;
    w.weather.current_type = meta.weather_type;
    w.weather.timer = meta.weather_timer;
    w.saved_player = meta.saved_player;
    w
}

/// Wczytuje slot Singleplayer: błyskawicznie z `.rcr` (`slot_meta.bin`) albo automatycznie konwertuje
/// stary plik `rustcraft_world_XX.bin` (`RUSTCRAFT1..11`) do `.rcr` i usuwa stary `.bin`.
pub fn load_or_convert_slot_world_with_progress<F>(
    slot: u8,
    mut on_progress: F,
) -> Result<World, String>
where
    F: FnMut(WorldLoadStage),
{
    let legacy_path_str = save_path(slot);
    let legacy_path = Path::new(&legacy_path_str);

    if slot_has_region_meta(slot) {
        on_progress(WorldLoadStage::ReadingSaveFile);
        let meta = SlotMeta::read_from_slot(slot)?;
        if file_exists(legacy_path) {
            let _ = remove_file(legacy_path);
        }
        on_progress(WorldLoadStage::FinalizingSpawn);
        return Ok(world_header_from_slot_meta(meta));
    }

    if file_exists(legacy_path) {
        let mut legacy_world = World::load_with_progress(&legacy_path_str, &mut on_progress)?;
        let converted = convert_world_to_slot_dir(slot, &mut legacy_world)?;
        let _ = remove_file(legacy_path);
        crate::log_info!(
            "SAVE",
            "Automatically converted legacy slot {} ('{}', {} chunks) to .rcr region format",
            slot,
            legacy_world.name,
            converted
        );
        let meta = SlotMeta::read_from_slot(slot)?;
        return Ok(world_header_from_slot_meta(meta));
    }

    Err(format!("No save found for slot {slot}"))
}

pub fn load_or_convert_slot_world(slot: u8) -> Result<World, String> {
    load_or_convert_slot_world_with_progress(slot, |_| {})
}

/// Zapisuje aktywną sesję Singleplayer do katalogu `.rcr`: zrzuca wyłącznie brudne chunki i stan serwera
/// oraz zapisuje lekki nagłówek `slot_meta.bin` (bez ponownej serializacji całego świata).
pub fn save_local_session_slot(
    session: &mut LocalServerSession,
    world: &mut World,
    camera: &Camera,
    player: &Player,
    slot: u8,
    thumbnail: Option<&[u32]>,
) -> Result<(), String> {
    if slot == 0 {
        return Ok(());
    }
    if let Some(thumb) = thumbnail {
        save_thumbnail(slot, thumb);
    }
    session.core.save_world()?;

    let slot_dir = save_slot_dir(slot);
    let chunk_count = count_region_chunks_in_dir(&slot_dir);
    let (sx, sy, sz) = session.core.config.spawn_pos;
    let gamemode = GameMode::from_u8(session.core.authoritative_gamemode(session.local_player_id));
    world.player_position = camera.position;
    world.gamemode = gamemode;
    world.time_of_day = session.core.time_of_day;
    world.weather = session.core.sim.weather.clone();

    let slot_meta = SlotMeta {
        seed: world.seed,
        gamemode,
        generator_type: world.generator_type,
        name: world.name.clone(),
        active_dimension: world.active_dimension,
        player_position: camera.position,
        world_spawn: Some(crate::core::math::Vec3::new(sx, sy, sz)),
        time_of_day: session.core.time_of_day,
        weather_type: session.core.sim.weather.current_type,
        weather_timer: session.core.sim.weather.timer,
        chunk_count,
        saved_player: Some(player.save_state()),
    };
    slot_meta.write_to_slot(slot)
}
