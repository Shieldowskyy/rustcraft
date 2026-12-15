//! Integracja plików regionów `.rcr` (`RCREG001`) z `WorldPersistence::Directory` oraz migracja ze starych plików `c.{cx}.{cz}.rc`.
//! Zapewnia bezproblemowy odczyt wsteczny legacy `.rc` oraz zgrupowany zapis paczkowy `RegionBatchEntry` z metadanymi `ChunkMeta`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::features::world::region_file::{
    local_index, read_chunk_slot, region_coords, region_file_name, write_chunk_batch,
    write_single_chunk, ChunkMeta, RegionChunkUpdate,
};
use crate::features::world::{decode_chunk_payload, encode_chunk_payload, Chunk, DimensionId};
use crate::platform::storage::{list_dir_files, read_file, remove_file};

pub(super) const LEGACY_CHUNK_MAGIC_V1: &[u8; 6] = b"RCCHK1";
pub(super) const LEGACY_CHUNK_MAGIC_V2: &[u8; 6] = b"RCCHK2";

/// Pojedynczy chunk przygotowany (zero-copy `Arc`) do zgrupowanego zapisu w pliku `.rcr`.
pub struct RegionBatchEntry {
    pub cx: i32,
    pub cz: i32,
    pub blocks: Arc<Vec<u8>>,
    pub biomes: Arc<[u8; 256]>,
    pub fluid_meta: Option<Arc<Vec<u8>>>,
    pub precompressed: Option<Arc<Vec<u8>>>,
    pub meta: ChunkMeta,
}

/// Statystyki migracji świata ze starych plików `c.{cx}.{cz}.rc` na indeksowane regiony `.rcr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MigrateStats {
    pub migrated_chunks: usize,
    pub regions_written: usize,
    pub legacy_files_removed: usize,
}

pub fn dim_dir_name(dim: DimensionId) -> &'static str {
    match dim {
        DimensionId::Overworld => "overworld",
        DimensionId::Rether => "rether",
    }
}

pub fn region_dir_path(root: &Path, dim: DimensionId) -> PathBuf {
    root.join("region").join(dim_dir_name(dim))
}

pub fn region_file_path(root: &Path, dim: DimensionId, rx: i32, rz: i32) -> PathBuf {
    region_dir_path(root, dim).join(region_file_name(rx, rz))
}

pub(super) fn legacy_chunk_file_path(root: &Path, dim: DimensionId, cx: i32, cz: i32) -> PathBuf {
    root.join(dim_dir_name(dim)).join(format!("c.{cx}.{cz}.rc"))
}

fn parse_legacy_chunk_filename(name: &str) -> Option<(i32, i32)> {
    let inner = name.strip_prefix("c.")?.strip_suffix(".rc")?;
    let mut parts = inner.split('.');
    let cx = parts.next()?.parse::<i32>().ok()?;
    let cz = parts.next()?.parse::<i32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((cx, cz))
}

fn decode_legacy_rc_file(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() <= LEGACY_CHUNK_MAGIC_V2.len() {
        return None;
    }
    if &bytes[..LEGACY_CHUNK_MAGIC_V2.len()] == LEGACY_CHUNK_MAGIC_V2
        || &bytes[..LEGACY_CHUNK_MAGIC_V1.len()] == LEGACY_CHUNK_MAGIC_V1
    {
        Some(&bytes[LEGACY_CHUNK_MAGIC_V2.len()..])
    } else {
        None
    }
}

/// Wczytuje chunk `(cx, cz)` wraz z `ChunkMeta` z pliku `.rcr` (z automatycznym fallbackiem do legacy `c.{cx}.{cz}.rc`).
pub(super) fn load_region_or_legacy_chunk(
    root: &Path,
    dim: DimensionId,
    cx: i32,
    cz: i32,
) -> Option<(Chunk, ChunkMeta)> {
    let (rx, rz) = region_coords(cx, cz);
    let rcr_path = region_file_path(root, dim, rx, rz);
    match read_chunk_slot(&rcr_path, cx, cz) {
        Ok(Some((payload, meta))) => {
            if let Ok((blocks, biomes, fluid_meta)) = decode_chunk_payload(&payload) {
                let mut chunk = Chunk::new_with_biomes(cx, cz, blocks, biomes, true);
                chunk.fluid_meta = fluid_meta.map(Arc::new);
                return Some((chunk, meta));
            }
        }
        Ok(None) => {}
        Err(err) => {
            crate::log_warn!(
                "WORLD",
                "Corrupted region slot ({}, {}) in '{}': {}",
                cx,
                cz,
                rcr_path.display(),
                err
            );
        }
    }

    let legacy_path = legacy_chunk_file_path(root, dim, cx, cz);
    let bytes = read_file(&legacy_path).ok()?;
    let payload = decode_legacy_rc_file(&bytes)?;
    let (blocks, biomes, fluid_meta) = decode_chunk_payload(payload).ok()?;
    let mut chunk = Chunk::new_with_biomes(cx, cz, blocks, biomes, true);
    chunk.fluid_meta = fluid_meta.map(Arc::new);
    Some((chunk, ChunkMeta::default()))
}

/// Zapisuje pojedynczy chunk do odpowiadającego mu pliku regionu `.rcr`.
pub(super) fn save_single_region_chunk(
    root: &Path,
    dim: DimensionId,
    cx: i32,
    cz: i32,
    blocks: &[u8],
    biomes: &[u8; 256],
    fluid_meta: Option<&[u8]>,
    precompressed: Option<&[u8]>,
    meta: ChunkMeta,
) -> Result<(), String> {
    let (rx, rz) = region_coords(cx, cz);
    let path = region_file_path(root, dim, rx, rz);
    let encoded;
    let payload = if let Some(cached) = precompressed {
        cached
    } else {
        encoded = encode_chunk_payload(blocks, biomes, fluid_meta)?;
        &encoded
    };
    write_single_chunk(&path, cx, cz, payload, meta, true)
}

/// Zapisuje paczkę chunków z jednego regionu `(dim, rx, rz)` w jednej transakcji `.rcr`.
pub(super) fn save_region_chunk_batch(
    root: &Path,
    dim: DimensionId,
    rx: i32,
    rz: i32,
    entries: &[RegionBatchEntry],
) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    let path = region_file_path(root, dim, rx, rz);
    let mut freshly_encoded: Vec<Option<Vec<u8>>> = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.precompressed.is_some() {
            freshly_encoded.push(None);
        } else {
            let bytes = encode_chunk_payload(
                &entry.blocks,
                &entry.biomes,
                entry.fluid_meta.as_deref().map(Vec::as_slice),
            )?;
            freshly_encoded.push(Some(bytes));
        }
    }
    let updates: Vec<RegionChunkUpdate<'_>> = entries
        .iter()
        .zip(freshly_encoded.iter())
        .map(|(entry, enc)| {
            let payload = match (&entry.precompressed, enc) {
                (Some(cached), _) => cached.as_slice(),
                (None, Some(fresh)) => fresh.as_slice(),
                (None, None) => &[],
            };
            RegionChunkUpdate {
                local_idx: local_index(entry.cx, entry.cz),
                payload,
                meta: entry.meta,
            }
        })
        .collect();
    write_chunk_batch(&path, rx, rz, &updates, true)
}

/// Migruje wszystkie stare pliki `c.{cx}.{cz}.rc` w katalogu świata `root` do plików regionów `.rcr`.
pub fn migrate_legacy_chunks_to_regions(
    root: &Path,
    remove_legacy: bool,
) -> Result<MigrateStats, String> {
    let mut stats = MigrateStats::default();
    for dim in [DimensionId::Overworld, DimensionId::Rether] {
        let legacy_dir = root.join(dim_dir_name(dim));
        let files = list_dir_files(&legacy_dir)
            .map_err(|e| format!("failed to scan '{}': {e}", legacy_dir.display()))?;
        let mut by_region: HashMap<(i32, i32), Vec<(PathBuf, usize, Vec<u8>)>> = HashMap::new();

        for file_path in files {
            let Some(fname) = file_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some((cx, cz)) = parse_legacy_chunk_filename(fname) else {
                continue;
            };
            let Ok(raw) = read_file(&file_path) else {
                continue;
            };
            let Some(payload) = decode_legacy_rc_file(&raw) else {
                continue;
            };
            let (rx, rz) = region_coords(cx, cz);
            by_region.entry((rx, rz)).or_default().push((
                file_path,
                local_index(cx, cz),
                payload.to_vec(),
            ));
        }

        for ((rx, rz), items) in by_region {
            let rcr_path = region_file_path(root, dim, rx, rz);
            let updates: Vec<RegionChunkUpdate<'_>> = items
                .iter()
                .map(|(_, idx, payload)| RegionChunkUpdate {
                    local_idx: *idx,
                    payload: payload.as_slice(),
                    meta: ChunkMeta::default(),
                })
                .collect();
            write_chunk_batch(&rcr_path, rx, rz, &updates, true)?;
            stats.regions_written += 1;
            stats.migrated_chunks += items.len();
            if remove_legacy {
                for (legacy_path, _, _) in items {
                    if remove_file(&legacy_path).is_ok() {
                        stats.legacy_files_removed += 1;
                    }
                }
            }
        }
    }
    Ok(stats)
}
