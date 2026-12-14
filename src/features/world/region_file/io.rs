//! Operacje odczytu `O(1)`, dwufazowego zapisu paczkowego (CoW) oraz usuwania slotów w plikach `.rcr`.
//! Zero bezpośredniego `std::fs` i `#[cfg]` — całe I/O przechodzi przez `crate::platform::storage`.

use std::path::Path;

use crate::platform::storage::{
    file_exists, file_metadata, read_file_range, write_file_patches,
};

use super::alloc::SectorAllocator;
use super::header::{
    local_index, region_coords, sectors_for_len, RegionHeader, SlotEntry, HEADER_BYTES,
    META_TABLE_OFFSET, REGION_CHUNKS, REGION_FORMAT_VERSION, REGION_MAGIC, SECTOR_BYTES,
    SLOT_ENTRY_BYTES, SLOT_TABLE_OFFSET,
};
use super::meta::{compute_payload_checksum, ChunkMeta, CHUNK_META_BYTES};

/// Wczytuje pełny 76-kilobajtowy nagłówek pliku regionu `.rcr` (bez czytania żadnych bloków).
/// Zwraca `Ok(None)`, jeśli plik jeszcze nie istnieje.
pub fn read_region_header(path: &Path) -> Result<Option<RegionHeader>, String> {
    if !file_exists(path) {
        return Ok(None);
    }
    let mut buf = vec![0u8; HEADER_BYTES];
    read_file_range(path, 0, &mut buf)
        .map_err(|e| format!("failed to read region header '{}': {e}", path.display()))?;
    RegionHeader::decode_full(&buf).map(Some)
}

/// Odczytuje pojedynczy chunk `(cx, cz)` metodą `O(1)` (`seek` do wpisu slotu + `seek` do payloadu).
pub fn read_chunk_slot(
    path: &Path,
    cx: i32,
    cz: i32,
) -> Result<Option<(Vec<u8>, ChunkMeta)>, String> {
    if !file_exists(path) {
        return Ok(None);
    }
    let mut super_head = [0u8; 12];
    read_file_range(path, 0, &mut super_head)
        .map_err(|e| format!("failed to read region superblock '{}': {e}", path.display()))?;
    if &super_head[0..8] != REGION_MAGIC {
        return Err(format!("invalid region magic in '{}'", path.display()));
    }
    let ver = u32::from_le_bytes([super_head[8], super_head[9], super_head[10], super_head[11]]);
    if ver != REGION_FORMAT_VERSION {
        return Err(format!("unsupported region version {ver} in '{}'", path.display()));
    }

    let idx = local_index(cx, cz);
    let mut slot_buf = [0u8; SLOT_ENTRY_BYTES];
    read_file_range(
        path,
        (SLOT_TABLE_OFFSET + idx * SLOT_ENTRY_BYTES) as u64,
        &mut slot_buf,
    )
    .map_err(|e| format!("failed to read slot entry ({cx},{cz}): {e}"))?;
    let slot = SlotEntry::decode(&slot_buf).unwrap_or(SlotEntry::EMPTY);
    if slot.is_empty() {
        return Ok(None);
    }

    let mut meta_buf = [0u8; CHUNK_META_BYTES];
    read_file_range(
        path,
        (META_TABLE_OFFSET + idx * CHUNK_META_BYTES) as u64,
        &mut meta_buf,
    )
    .map_err(|e| format!("failed to read chunk meta ({cx},{cz}): {e}"))?;
    let meta = ChunkMeta::decode(&meta_buf).unwrap_or_default();

    let byte_offset = u64::from(slot.offset_sectors) * (SECTOR_BYTES as u64);
    let len = slot.payload_len as usize;
    if let Some(fmeta) = file_metadata(path) {
        if byte_offset.saturating_add(len as u64) > fmeta.size_bytes {
            return Err(format!(
                "truncated region payload for chunk ({cx},{cz}) in '{}'",
                path.display()
            ));
        }
    }
    let mut payload = vec![0u8; len];
    read_file_range(path, byte_offset, &mut payload)
        .map_err(|e| format!("failed to read chunk payload ({cx},{cz}): {e}"))?;

    if meta.payload_checksum != 0 {
        let actual = compute_payload_checksum(&payload);
        if actual != meta.payload_checksum {
            return Err(format!(
                "chunk ({cx},{cz}) checksum mismatch (expected {:08x}, got {:08x})",
                meta.payload_checksum, actual
            ));
        }
    }
    Ok(Some((payload, meta)))
}

/// Pojedynczy element paczkowego zapisu chunków do jednego pliku `.rcr`.
pub struct RegionChunkUpdate<'a> {
    pub local_idx: usize,
    pub payload: &'a [u8],
    pub meta: ChunkMeta,
}

/// Zapisuje paczkę zaktualizowanych chunków należących do regionu `(rx, rz)` w jednej dwufazowej transakcji CoW.
pub fn write_chunk_batch(
    path: &Path,
    rx: i32,
    rz: i32,
    updates: &[RegionChunkUpdate<'_>],
    sync: bool,
) -> Result<(), String> {
    if updates.is_empty() {
        return Ok(());
    }
    let existed = file_exists(path);
    let mut header = if existed {
        read_region_header(path)?.unwrap_or_else(|| RegionHeader::new_empty(rx, rz))
    } else {
        RegionHeader::new_empty(rx, rz)
    };

    let mut allocator = SectorAllocator::from_committed_slots(&header.slots);
    let mut padded_payloads: Vec<(u64, Vec<u8>)> = Vec::with_capacity(updates.len());
    let mut slot_patches: Vec<(u64, [u8; SLOT_ENTRY_BYTES])> = Vec::with_capacity(updates.len());
    let mut meta_patches: Vec<(u64, [u8; CHUNK_META_BYTES])> = Vec::with_capacity(updates.len());

    // Jeśli wiele wpisów w tej samej paczce dotyczy tego samego `local_idx`, wygrywa ostatni.
    for upd in updates {
        if upd.local_idx >= REGION_CHUNKS || upd.payload.is_empty() {
            continue;
        }
        let needed = sectors_for_len(upd.payload.len());
        let start_sector = allocator.allocate(needed);
        let padded_len = (needed as usize) * SECTOR_BYTES;
        let mut sector_buf = vec![0u8; padded_len];
        sector_buf[..upd.payload.len()].copy_from_slice(upd.payload);

        let mut meta = upd.meta;
        meta.payload_checksum = compute_payload_checksum(upd.payload);

        let slot = SlotEntry {
            offset_sectors: start_sector,
            payload_len: upd.payload.len() as u32,
        };
        header.slots[upd.local_idx] = slot;
        header.metas[upd.local_idx] = meta;

        padded_payloads.push((u64::from(start_sector) * (SECTOR_BYTES as u64), sector_buf));
        slot_patches.push((
            (SLOT_TABLE_OFFSET + upd.local_idx * SLOT_ENTRY_BYTES) as u64,
            slot.encode(),
        ));
        meta_patches.push((
            (META_TABLE_OFFSET + upd.local_idx * CHUNK_META_BYTES) as u64,
            meta.encode(),
        ));
    }

    let body_refs: Vec<(u64, &[u8])> = padded_payloads
        .iter()
        .map(|(off, bytes)| (*off, bytes.as_slice()))
        .collect();

    let superblock;
    let full_header;
    let mut header_refs: Vec<(u64, &[u8])> = Vec::with_capacity(slot_patches.len() * 2 + 1);
    if !existed {
        full_header = header.encode_full();
        header_refs.push((0, full_header.as_slice()));
    } else {
        superblock = header.encode_superblock();
        let _ = superblock;
        for (off, bytes) in &slot_patches {
            header_refs.push((*off, bytes.as_slice()));
        }
        for (off, bytes) in &meta_patches {
            header_refs.push((*off, bytes.as_slice()));
        }
    }

    write_file_patches(path, HEADER_BYTES as u64, &body_refs, &header_refs, sync)
        .map_err(|e| format!("failed to write region batch '{}': {e}", path.display()))
}

/// Zapisuje pojedynczy chunk `(cx, cz)` do odpowiadającego mu pliku regionu `.rcr`.
pub fn write_single_chunk(
    path: &Path,
    cx: i32,
    cz: i32,
    payload: &[u8],
    meta: ChunkMeta,
    sync: bool,
) -> Result<(), String> {
    let (rx, rz) = region_coords(cx, cz);
    let upd = RegionChunkUpdate {
        local_idx: local_index(cx, cz),
        payload,
        meta,
    };
    write_chunk_batch(path, rx, rz, &[upd], sync)
}

/// Zeruje wskazane sloty `0..1024` w tabeli nagłówka regionu (`O(1)` dla `/world trim`).
/// Zwraca liczbę faktycznie usuniętych (wcześniej niepustych) chunków.
pub fn delete_chunk_slots(path: &Path, indices: &[usize], sync: bool) -> Result<usize, String> {
    let Some(mut header) = read_region_header(path)? else {
        return Ok(0);
    };
    let empty_slot = SlotEntry::EMPTY.encode();
    let empty_meta = ChunkMeta::empty().encode();
    let mut patches: Vec<(u64, &[u8])> = Vec::with_capacity(indices.len() * 2);
    let mut removed = 0usize;

    for &idx in indices {
        if idx >= REGION_CHUNKS || header.slots[idx].is_empty() {
            continue;
        }
        header.slots[idx] = SlotEntry::EMPTY;
        header.metas[idx] = ChunkMeta::empty();
        patches.push(((SLOT_TABLE_OFFSET + idx * SLOT_ENTRY_BYTES) as u64, &empty_slot));
        patches.push(((META_TABLE_OFFSET + idx * CHUNK_META_BYTES) as u64, &empty_meta));
        removed += 1;
    }
    if removed == 0 {
        return Ok(0);
    }
    write_file_patches(path, HEADER_BYTES as u64, &[], &patches, sync)
        .map_err(|e| format!("failed to delete chunk slots in '{}': {e}", path.display()))?;
    Ok(removed)
}
