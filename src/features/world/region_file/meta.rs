//! Metadane pojedynczego chunka (`ChunkMeta`, 64 B) oraz flagi (`ChunkFlags`) zapisywane w nagłówku pliku `.rcr`.
//! Pozwalają na błyskawiczne filtrowanie i `/world trim` po samym nagłówku bez dekompresji bloków.

pub const CHUNK_META_BYTES: usize = 64;
pub const CURRENT_GENERATOR_VERSION: u16 = 1;

/// Bitowe flagi stanu i ochrony pojedynczego chunka w pliku regionu `.rcr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChunkFlags(pub u16);

impl ChunkFlags {
    pub const NONE: Self = Self(0);
    pub const PROTECTED: Self = Self(1 << 0);
    pub const PREGENERATED: Self = Self(1 << 1);
    pub const SCHEMATIC_PASTED: Self = Self(1 << 2);
    pub const PLAYER_EDITED: Self = Self(1 << 3);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

/// Stałorozmiarowy (64 B) rekord metadanych chunka w tabeli nagłówkowej `.rcr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkMeta {
    pub generator_version: u16,
    pub flags: ChunkFlags,
    pub player_edit_count: u32,
    pub created_tick: u64,
    pub last_save_tick: u64,
    pub last_player_edit_tick: u64,
    pub inhabited_ticks: u64,
    pub payload_checksum: u32,
}

impl Default for ChunkMeta {
    fn default() -> Self {
        Self {
            generator_version: CURRENT_GENERATOR_VERSION,
            flags: ChunkFlags::NONE,
            player_edit_count: 0,
            created_tick: 0,
            last_save_tick: 0,
            last_player_edit_tick: 0,
            inhabited_ticks: 0,
            payload_checksum: 0,
        }
    }
}

impl ChunkMeta {
    pub const fn empty() -> Self {
        Self {
            generator_version: 0,
            flags: ChunkFlags::NONE,
            player_edit_count: 0,
            created_tick: 0,
            last_save_tick: 0,
            last_player_edit_tick: 0,
            inhabited_ticks: 0,
            payload_checksum: 0,
        }
    }

    #[inline]
    pub const fn has_player_edits(&self) -> bool {
        self.player_edit_count > 0
            || self.last_player_edit_tick > 0
            || self.flags.contains(ChunkFlags::PLAYER_EDITED)
    }

    pub fn encode(&self) -> [u8; CHUNK_META_BYTES] {
        let mut out = [0u8; CHUNK_META_BYTES];
        out[0..2].copy_from_slice(&self.generator_version.to_le_bytes());
        out[2..4].copy_from_slice(&self.flags.0.to_le_bytes());
        out[4..8].copy_from_slice(&self.player_edit_count.to_le_bytes());
        out[8..16].copy_from_slice(&self.created_tick.to_le_bytes());
        out[16..24].copy_from_slice(&self.last_save_tick.to_le_bytes());
        out[24..32].copy_from_slice(&self.last_player_edit_tick.to_le_bytes());
        out[32..40].copy_from_slice(&self.inhabited_ticks.to_le_bytes());
        out[40..44].copy_from_slice(&self.payload_checksum.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < CHUNK_META_BYTES {
            return None;
        }
        Some(Self {
            generator_version: u16::from_le_bytes([bytes[0], bytes[1]]),
            flags: ChunkFlags(u16::from_le_bytes([bytes[2], bytes[3]])),
            player_edit_count: u32::from_le_bytes(bytes[4..8].try_into().ok()?),
            created_tick: u64::from_le_bytes(bytes[8..16].try_into().ok()?),
            last_save_tick: u64::from_le_bytes(bytes[16..24].try_into().ok()?),
            last_player_edit_tick: u64::from_le_bytes(bytes[24..32].try_into().ok()?),
            inhabited_ticks: u64::from_le_bytes(bytes[32..40].try_into().ok()?),
            payload_checksum: u32::from_le_bytes(bytes[40..44].try_into().ok()?),
        })
    }
}

/// Szybka 32-bitowa suma kontrolna FNV-1a (zawsze niezerowa dla niepustych danych) do weryfikacji integralności slotu.
pub fn compute_payload_checksum(payload: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in payload {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    if hash == 0 {
        1
    } else {
        hash
    }
}
