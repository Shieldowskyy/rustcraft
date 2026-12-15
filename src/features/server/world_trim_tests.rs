//! Testy jednostkowe Fazy 2 (`/world trim`): filtrowanie po `inhabited_ticks`, `--no-edits`,
//! `--outside-radius`, ochrona regionów i kontenerów, `--dry-run` oraz `--backup`.

use std::path::PathBuf;

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::region_file::{ChunkFlags, ChunkMeta};
use crate::features::world::{ChestData, Chunk, DimensionId, WorldGeneratorType};

use super::api::{OwnerId, RegionFlags};
use super::core::{ServerCore, ServerCoreConfig};
use super::permissions::{OpsStore, PermissionLevel};
use super::persistence::WorldPersistence;
use super::persistence_regions::region_file_path;
use super::world_trim::{parse_duration_ticks, parse_trim_args, trim_world_chunks};

fn temp_trim_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rustcraft_trim_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn parse_trim_duration_and_flags() {
    assert_eq!(parse_duration_ticks("30s"), Some(600));
    assert_eq!(parse_duration_ticks("5m"), Some(6000));
    assert_eq!(parse_duration_ticks("1h"), Some(72_000));
    assert_eq!(parse_duration_ticks("120t"), Some(120));
    assert!(parse_trim_args(&[]).is_err());

    let opts = parse_trim_args(&[
        "overworld",
        "--inhabited",
        "5m",
        "--no-edits",
        "--outside-radius",
        "4",
        "--dry-run",
        "--backup",
    ])
    .unwrap();
    assert_eq!(opts.dimension, Some(DimensionId::Overworld));
    assert_eq!(opts.max_inhabited_ticks, Some(6000));
    assert!(opts.require_no_edits);
    assert_eq!(opts.outside_radius_chunks, Some(4));
    assert!(opts.dry_run);
    assert!(opts.backup);
}

#[test]
fn trim_respects_filters_protects_regions_and_containers_and_supports_dry_run_and_backup() {
    let root = temp_trim_dir("filters");
    let persistence = WorldPersistence::Directory(root.clone());
    let mut cfg = ServerCoreConfig::default();
    cfg.spawn_pos = (8.0, 64.0, 8.0);
    let mut core = ServerCore::new(
        cfg,
        OpsStore::memory(PermissionLevel::Owner),
        persistence.clone(),
    );

    let save_chunk_with_meta = |cx: i32, cz: i32, meta: ChunkMeta| {
        let mut c = Chunk::generate_for_dimension(
            cx,
            cz,
            1234,
            WorldGeneratorType::Superflat,
            DimensionId::Overworld,
        );
        c.set_local(1, 10, 1, BlockId::Stone);
        persistence
            .save_chunk_parts(
                DimensionId::Overworld,
                cx,
                cz,
                &c.blocks,
                &c.biomes,
                None,
                None,
                meta,
            )
            .unwrap();
    };

    // (10, 10): untouched, low inhabited -> SHOULD BE TRIMMED
    save_chunk_with_meta(
        10,
        10,
        ChunkMeta {
            inhabited_ticks: 40,
            ..ChunkMeta::default()
        },
    );
    // (11, 10): edited by player -> KEPT by --no-edits
    save_chunk_with_meta(
        11,
        10,
        ChunkMeta {
            inhabited_ticks: 20,
            player_edit_count: 3,
            flags: ChunkFlags::PLAYER_EDITED,
            ..ChunkMeta::default()
        },
    );
    // (12, 10): high inhabited_ticks -> KEPT by --inhabited 5m
    save_chunk_with_meta(
        12,
        10,
        ChunkMeta {
            inhabited_ticks: 10_000,
            ..ChunkMeta::default()
        },
    );
    // (13, 10): untouched, low inhabited, but inside a WorldGuard region -> PROTECTED
    save_chunk_with_meta(
        13,
        10,
        ChunkMeta {
            inhabited_ticks: 10,
            ..ChunkMeta::default()
        },
    );
    core.api.regions.define_box(
        OwnerId::CORE,
        "protected_plot".to_string(),
        DimensionId::Overworld,
        IVec3::new(13 * 16, 0, 10 * 16),
        IVec3::new(13 * 16 + 15, 127, 10 * 16 + 15),
        RegionFlags::default(),
    );
    // (14, 10): untouched, low inhabited, but contains a chest -> PROTECTED
    save_chunk_with_meta(
        14,
        10,
        ChunkMeta {
            inhabited_ticks: 10,
            ..ChunkMeta::default()
        },
    );
    core.sim.chests.insert(
        (DimensionId::Overworld, IVec3::new(14 * 16 + 2, 20, 10 * 16 + 2)),
        ChestData::new(),
    );

    // 1. Dry-run must match only (10, 10) and leave disk untouched
    let dry_opts = parse_trim_args(&[
        "overworld",
        "--inhabited",
        "5m",
        "--no-edits",
        "--dry-run",
    ])
    .unwrap();
    let dry_rep = trim_world_chunks(&mut core, &dry_opts).unwrap();
    assert_eq!(dry_rep.chunks_scanned, 5);
    assert_eq!(dry_rep.chunks_matched, 1);
    assert_eq!(dry_rep.skipped_protected, 2);
    assert_eq!(dry_rep.chunks_trimmed, 0);
    assert!(persistence.load_chunk(DimensionId::Overworld, 10, 10).is_some());

    // 2. Real trim with --backup removes (10, 10), creates .rcr.bak, and keeps all 4 other chunks
    let real_opts = parse_trim_args(&[
        "overworld",
        "--inhabited",
        "5m",
        "--no-edits",
        "--backup",
    ])
    .unwrap();
    let rep = trim_world_chunks(&mut core, &real_opts).unwrap();
    assert_eq!(rep.chunks_trimmed, 1);
    assert_eq!(rep.skipped_protected, 2);
    assert!(persistence.load_chunk(DimensionId::Overworld, 10, 10).is_none());
    assert!(persistence.load_chunk(DimensionId::Overworld, 11, 10).is_some());
    assert!(persistence.load_chunk(DimensionId::Overworld, 12, 10).is_some());
    assert!(persistence.load_chunk(DimensionId::Overworld, 13, 10).is_some());
    assert!(persistence.load_chunk(DimensionId::Overworld, 14, 10).is_some());

    let bak = region_file_path(&root, DimensionId::Overworld, 0, 0).with_extension("rcr.bak");
    assert!(bak.exists(), "--backup must create .rcr.bak before modifying region");

    let _ = std::fs::remove_dir_all(&root);
}
