//! Indeksowany format plików regionów `.rcr` (`RCREG001`, 32x32 chunki, sektory 4 KiB, metadane `ChunkMeta`).
//! Zapewnia dostęp `O(1)` do pojedynczych chunków, bezpieczny zapis paczkowy CoW oraz szybkie skanowanie pod `/world trim`.

mod alloc;
mod compact;
mod header;
mod io;
mod meta;
#[cfg(test)]
mod tests;

pub use compact::{compact_region_file, CompactStats};
pub use header::{
    chunk_pos_from_index, local_index, parse_region_file_name, region_coords, region_file_name,
    sectors_for_len, RegionHeader, SlotEntry, HEADER_BYTES, HEADER_SECTORS, REGION_CHUNKS,
    REGION_FORMAT_VERSION, REGION_MAGIC, REGION_SIDE, SECTOR_BYTES,
};
pub use io::{
    delete_chunk_slots, read_chunk_slot, read_region_header, write_chunk_batch, write_single_chunk,
    RegionChunkUpdate,
};
pub use meta::{
    compute_payload_checksum, ChunkFlags, ChunkMeta, CHUNK_META_BYTES, CURRENT_GENERATOR_VERSION,
};
