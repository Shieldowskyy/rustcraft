//! Kompaktowanie plików regionów `.rcr` — usuwa wolne dziury po nadpisanych i przyciętych (`trim`) chunkach.
//! Zapisuje zwarty obraz metodą atomowej podmiany pliku (`platform::storage::write_file`).

use std::path::Path;

use crate::platform::storage::{
    file_metadata, read_file_range, remove_file, write_file,
};

use super::header::{
    sectors_for_len, SlotEntry, HEADER_BYTES, HEADER_SECTORS, REGION_CHUNKS, SECTOR_BYTES,
};
use super::io::read_region_header;

/// Statystyki operacji kompaktowania pojedynczego pliku `.rcr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactStats {
    pub live_chunks: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

impl CompactStats {
    #[inline]
    pub const fn reclaimed_bytes(&self) -> u64 {
        self.bytes_before.saturating_sub(self.bytes_after)
    }
}

/// Przepisuje wszystkie aktywne sloty pliku `.rcr` ciasno bez dziur sektorowych (lub usuwa całkowicie pusty plik regionu).
pub fn compact_region_file(path: &Path) -> Result<CompactStats, String> {
    let Some(mut header) = read_region_header(path)? else {
        return Ok(CompactStats::default());
    };
    let bytes_before = file_metadata(path).map_or(0, |m| m.size_bytes);
    let live_chunks = header.live_chunk_count();
    if live_chunks == 0 {
        let _ = remove_file(path);
        return Ok(CompactStats {
            live_chunks: 0,
            bytes_before,
            bytes_after: 0,
        });
    }

    let mut total_data_sectors: u32 = 0;
    let mut payloads: Vec<(usize, Vec<u8>, u32)> = Vec::with_capacity(live_chunks);

    for idx in 0..REGION_CHUNKS {
        let slot = header.slots[idx];
        if slot.is_empty() {
            continue;
        }
        let len = slot.payload_len as usize;
        let off = u64::from(slot.offset_sectors) * (SECTOR_BYTES as u64);
        let mut data = vec![0u8; len];
        read_file_range(path, off, &mut data).map_err(|e| {
            format!(
                "compact failed reading slot {idx} from '{}': {e}",
                path.display()
            )
        })?;
        let secs = sectors_for_len(len);
        total_data_sectors = total_data_sectors.saturating_add(secs);
        payloads.push((idx, data, secs));
    }

    let total_bytes = HEADER_BYTES + (total_data_sectors as usize) * SECTOR_BYTES;
    let mut next_sector = HEADER_SECTORS;
    for &(idx, ref data, secs) in &payloads {
        header.slots[idx] = SlotEntry {
            offset_sectors: next_sector,
            payload_len: data.len() as u32,
        };
        next_sector += secs;
    }

    let mut out = vec![0u8; total_bytes];
    let encoded_header = header.encode_full();
    out[..HEADER_BYTES].copy_from_slice(&encoded_header);

    for (idx, data, _) in payloads {
        let byte_off = (header.slots[idx].offset_sectors as usize) * SECTOR_BYTES;
        out[byte_off..byte_off + data.len()].copy_from_slice(&data);
    }

    write_file(path, &out)
        .map_err(|e| format!("failed to write compacted region '{}': {e}", path.display()))?;

    Ok(CompactStats {
        live_chunks,
        bytes_before,
        bytes_after: total_bytes as u64,
    })
}
