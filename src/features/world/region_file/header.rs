//! Nagłówek i indeksowanie współrzędnych formatu pliku regionu `.rcr` (`RCREG001`, 32x32 chunki).
//! Stały układ 19 sektorów 4 KiB (76 KiB): sektor 0 superblok, sektory 1..3 tabela offsetów, sektory 3..19 `ChunkMeta`.

use crate::core::coords::ChunkPos;

use super::meta::{ChunkMeta, CHUNK_META_BYTES};

pub const REGION_MAGIC: &[u8; 8] = b"RCREG001";
pub const REGION_FORMAT_VERSION: u32 = 1;
pub const REGION_SIDE: i32 = 32;
pub const REGION_CHUNKS: usize = 1024;
pub const SECTOR_BYTES: usize = 4096;
pub const SLOT_ENTRY_BYTES: usize = 8;

pub const SLOT_TABLE_OFFSET: usize = SECTOR_BYTES;
pub const META_TABLE_OFFSET: usize = SLOT_TABLE_OFFSET + REGION_CHUNKS * SLOT_ENTRY_BYTES;
pub const HEADER_BYTES: usize = META_TABLE_OFFSET + REGION_CHUNKS * CHUNK_META_BYTES;
pub const HEADER_SECTORS: u32 = (HEADER_BYTES / SECTOR_BYTES) as u32;

/// Wpis lokalizujący skompresowany payload pojedynczego chunka w pliku `.rcr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlotEntry {
    pub offset_sectors: u32,
    pub payload_len: u32,
}

impl SlotEntry {
    pub const EMPTY: Self = Self {
        offset_sectors: 0,
        payload_len: 0,
    };

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.offset_sectors < HEADER_SECTORS || self.payload_len == 0
    }

    #[inline]
    pub const fn sector_count(self) -> u32 {
        if self.is_empty() {
            0
        } else {
            sectors_for_len(self.payload_len as usize)
        }
    }

    pub fn encode(self) -> [u8; SLOT_ENTRY_BYTES] {
        let mut out = [0u8; SLOT_ENTRY_BYTES];
        out[0..4].copy_from_slice(&self.offset_sectors.to_le_bytes());
        out[4..8].copy_from_slice(&self.payload_len.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < SLOT_ENTRY_BYTES {
            return None;
        }
        Some(Self {
            offset_sectors: u32::from_le_bytes(bytes[0..4].try_into().ok()?),
            payload_len: u32::from_le_bytes(bytes[4..8].try_into().ok()?),
        })
    }
}

#[inline]
pub const fn sectors_for_len(len: usize) -> u32 {
    if len == 0 {
        0
    } else {
        len.div_ceil(SECTOR_BYTES) as u32
    }
}

/// Mapuje współrzędne chunka `(cx, cz)` na współrzędne regionu `(rx, rz)` przesunięciem arytmetycznym `>> 5`.
#[inline]
pub const fn region_coords(cx: i32, cz: i32) -> (i32, i32) {
    (cx >> 5, cz >> 5)
}

/// Zwraca indeks slotu `0..1024` wewnątrz pliku regionu `32x32`.
#[inline]
pub const fn local_index(cx: i32, cz: i32) -> usize {
    (((cz & 31) as usize) << 5) | ((cx & 31) as usize)
}

/// Odtwarza globalny `ChunkPos` z pary regionu `(rx, rz)` i lokalnego indeksu `0..1024`.
#[inline]
pub const fn chunk_pos_from_index(rx: i32, rz: i32, idx: usize) -> ChunkPos {
    let lx = (idx & 31) as i32;
    let lz = ((idx >> 5) & 31) as i32;
    ChunkPos::new((rx << 5) | lx, (rz << 5) | lz)
}

pub fn region_file_name(rx: i32, rz: i32) -> String {
    format!("r.{rx}.{rz}.rcr")
}

pub fn parse_region_file_name(file_name: &str) -> Option<(i32, i32)> {
    let inner = file_name.strip_prefix("r.")?.strip_suffix(".rcr")?;
    let mut parts = inner.split('.');
    let rx = parts.next()?.parse::<i32>().ok()?;
    let rz = parts.next()?.parse::<i32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((rx, rz))
}

/// Pełny zdekodowany nagłówek regionu (alokowany na stercie w `Vec`, aby uniknąć dużych tablic na stosie Vity).
#[derive(Clone, Debug)]
pub struct RegionHeader {
    pub region_x: i32,
    pub region_z: i32,
    pub slots: Vec<SlotEntry>,
    pub metas: Vec<ChunkMeta>,
}

impl RegionHeader {
    pub fn new_empty(region_x: i32, region_z: i32) -> Self {
        Self {
            region_x,
            region_z,
            slots: vec![SlotEntry::EMPTY; REGION_CHUNKS],
            metas: vec![ChunkMeta::empty(); REGION_CHUNKS],
        }
    }

    pub fn live_chunk_count(&self) -> usize {
        self.slots.iter().filter(|s| !s.is_empty()).count()
    }

    pub fn encode_superblock(&self) -> Vec<u8> {
        let mut sector0 = vec![0u8; SECTOR_BYTES];
        sector0[0..8].copy_from_slice(REGION_MAGIC);
        sector0[8..12].copy_from_slice(&REGION_FORMAT_VERSION.to_le_bytes());
        sector0[12..16].copy_from_slice(&self.region_x.to_le_bytes());
        sector0[16..20].copy_from_slice(&self.region_z.to_le_bytes());
        sector0
    }

    pub fn encode_full(&self) -> Vec<u8> {
        let mut buf = vec![0u8; HEADER_BYTES];
        buf[0..8].copy_from_slice(REGION_MAGIC);
        buf[8..12].copy_from_slice(&REGION_FORMAT_VERSION.to_le_bytes());
        buf[12..16].copy_from_slice(&self.region_x.to_le_bytes());
        buf[16..20].copy_from_slice(&self.region_z.to_le_bytes());
        for idx in 0..REGION_CHUNKS {
            let s_off = SLOT_TABLE_OFFSET + idx * SLOT_ENTRY_BYTES;
            buf[s_off..s_off + SLOT_ENTRY_BYTES].copy_from_slice(&self.slots[idx].encode());
            let m_off = META_TABLE_OFFSET + idx * CHUNK_META_BYTES;
            buf[m_off..m_off + CHUNK_META_BYTES].copy_from_slice(&self.metas[idx].encode());
        }
        buf
    }

    pub fn decode_full(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < HEADER_BYTES {
            return Err("region header shorter than 76 KiB".to_string());
        }
        if &bytes[0..8] != REGION_MAGIC {
            return Err("invalid region file magic".to_string());
        }
        let ver = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        if ver != REGION_FORMAT_VERSION {
            return Err(format!("unsupported region format version {ver}"));
        }
        let region_x = i32::from_le_bytes(bytes[12..16].try_into().unwrap());
        let region_z = i32::from_le_bytes(bytes[16..20].try_into().unwrap());
        let mut slots = Vec::with_capacity(REGION_CHUNKS);
        let mut metas = Vec::with_capacity(REGION_CHUNKS);
        for idx in 0..REGION_CHUNKS {
            let s_off = SLOT_TABLE_OFFSET + idx * SLOT_ENTRY_BYTES;
            let slot = SlotEntry::decode(&bytes[s_off..s_off + SLOT_ENTRY_BYTES])
                .unwrap_or(SlotEntry::EMPTY);
            let m_off = META_TABLE_OFFSET + idx * CHUNK_META_BYTES;
            let meta = ChunkMeta::decode(&bytes[m_off..m_off + CHUNK_META_BYTES])
                .unwrap_or_else(ChunkMeta::empty);
            slots.push(slot);
            metas.push(meta);
        }
        Ok(Self {
            region_x,
            region_z,
            slots,
            metas,
        })
    }
}
