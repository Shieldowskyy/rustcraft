//! Typy rekordów audytu (`AuditRecord`, `BulkOpRecord`, `AuditCause`) dla podsystemu CoreProtect.
//! Stały format binarny (48 B na rekord) umożliwia szybki zapis sekwencyjny i kompaktowy indeks w RAM.

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::DimensionId;

use super::super::block_change::ChangeCause;

pub const AUDIT_RECORD_BYTES: usize = 48;

/// Skompaktowany kod przyczyny zmiany bloku w logu audytu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AuditCause {
    Break = 0,
    Place = 1,
    Interact = 2,
    Cascade = 3,
    Explosion = 4,
    Fluid = 5,
    Gravity = 6,
    Growth = 7,
    Decay = 8,
    Ruststone = 9,
    Portal = 10,
    Script = 11,
    Edit = 12,
    Rollback = 13,
}

impl AuditCause {
    pub const fn from_change_cause(c: ChangeCause) -> Self {
        match c {
            ChangeCause::Break => Self::Break,
            ChangeCause::Place => Self::Place,
            ChangeCause::Interact => Self::Interact,
            ChangeCause::Cascade => Self::Cascade,
            ChangeCause::Explosion => Self::Explosion,
            ChangeCause::Fluid => Self::Fluid,
            ChangeCause::Gravity => Self::Gravity,
            ChangeCause::Growth => Self::Growth,
            ChangeCause::Decay => Self::Decay,
            ChangeCause::Ruststone => Self::Ruststone,
            ChangeCause::Portal => Self::Portal,
            ChangeCause::Script => Self::Script,
            ChangeCause::Edit(_) => Self::Edit,
            ChangeCause::Rollback(_) => Self::Rollback,
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Break,
            1 => Self::Place,
            2 => Self::Interact,
            3 => Self::Cascade,
            4 => Self::Explosion,
            5 => Self::Fluid,
            6 => Self::Gravity,
            7 => Self::Growth,
            8 => Self::Decay,
            9 => Self::Ruststone,
            10 => Self::Portal,
            11 => Self::Script,
            12 => Self::Edit,
            _ => Self::Rollback,
        }
    }

    pub fn parse_label(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "break" | "-block" => Some(Self::Break),
            "place" | "+block" => Some(Self::Place),
            "interact" | "use" => Some(Self::Interact),
            "cascade" => Some(Self::Cascade),
            "explosion" | "tnt" => Some(Self::Explosion),
            "fluid" | "water" | "lava" => Some(Self::Fluid),
            "gravity" => Some(Self::Gravity),
            "growth" => Some(Self::Growth),
            "decay" => Some(Self::Decay),
            "ruststone" => Some(Self::Ruststone),
            "portal" => Some(Self::Portal),
            "script" => Some(Self::Script),
            "edit" | "worldedit" | "we" => Some(Self::Edit),
            "rollback" | "restore" => Some(Self::Rollback),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Break => "break",
            Self::Place => "place",
            Self::Interact => "interact",
            Self::Cascade => "cascade",
            Self::Explosion => "explosion",
            Self::Fluid => "fluid",
            Self::Gravity => "gravity",
            Self::Growth => "growth",
            Self::Decay => "decay",
            Self::Ruststone => "ruststone",
            Self::Portal => "portal",
            Self::Script => "script",
            Self::Edit => "edit",
            Self::Rollback => "rollback",
        }
    }
}

/// Pojedynczy rekord zmiany bloku w logu audytu (48 B na dysku).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditRecord {
    pub id: u64,
    pub timestamp_secs: u64,
    pub tick: u64,
    pub dim: DimensionId,
    pub x: i32,
    pub y: i16,
    pub z: i32,
    pub old_block: BlockId,
    pub old_meta: u8,
    pub new_block: BlockId,
    pub new_meta: u8,
    pub actor_idx: u32,
    pub cause: AuditCause,
    pub op_id: u32,
    pub rolled_back: bool,
}

impl AuditRecord {
    #[inline]
    pub const fn pos(&self) -> IVec3 {
        IVec3::new(self.x, self.y as i32, self.z)
    }

    #[inline]
    pub const fn chunk_coords(&self) -> (i32, i32) {
        (self.x >> 4, self.z >> 4)
    }

    pub fn encode(&self) -> [u8; AUDIT_RECORD_BYTES] {
        let mut out = [0u8; AUDIT_RECORD_BYTES];
        out[0..8].copy_from_slice(&self.id.to_le_bytes());
        out[8..16].copy_from_slice(&self.timestamp_secs.to_le_bytes());
        out[16..24].copy_from_slice(&self.tick.to_le_bytes());
        out[24..28].copy_from_slice(&self.x.to_le_bytes());
        out[28..30].copy_from_slice(&self.y.to_le_bytes());
        out[30..34].copy_from_slice(&self.z.to_le_bytes());
        out[34] = self.dim.to_u8();
        out[35] = self.old_block.to_u8();
        out[36] = self.old_meta;
        out[37] = self.new_block.to_u8();
        out[38] = self.new_meta;
        out[39] = self.cause as u8;
        out[40..44].copy_from_slice(&self.actor_idx.to_le_bytes());
        out[44..48].copy_from_slice(
            &((self.op_id & 0x7FFF_FFFF) | if self.rolled_back { 0x8000_0000 } else { 0 })
                .to_le_bytes(),
        );
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < AUDIT_RECORD_BYTES {
            return None;
        }
        let packed_op = u32::from_le_bytes(bytes[44..48].try_into().ok()?);
        Some(Self {
            id: u64::from_le_bytes(bytes[0..8].try_into().ok()?),
            timestamp_secs: u64::from_le_bytes(bytes[8..16].try_into().ok()?),
            tick: u64::from_le_bytes(bytes[16..24].try_into().ok()?),
            x: i32::from_le_bytes(bytes[24..28].try_into().ok()?),
            y: i16::from_le_bytes(bytes[28..30].try_into().ok()?),
            z: i32::from_le_bytes(bytes[30..34].try_into().ok()?),
            dim: DimensionId::from_u8(bytes[34]),
            old_block: BlockId::from_u8(bytes[35]),
            old_meta: bytes[36],
            new_block: BlockId::from_u8(bytes[37]),
            new_meta: bytes[38],
            cause: AuditCause::from_u8(bytes[39]),
            actor_idx: u32::from_le_bytes(bytes[40..44].try_into().ok()?),
            op_id: packed_op & 0x7FFF_FFFF,
            rolled_back: (packed_op & 0x8000_0000) != 0,
        })
    }
}

/// Zbiorczy wpis dużej operacji (WorldEdit, duży schemat, rollback) zamiast milionów pojedynczych wierszy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkOpRecord {
    pub op_id: u32,
    pub timestamp_secs: u64,
    pub actor_idx: u32,
    pub cause: AuditCause,
    pub dim: DimensionId,
    pub min: IVec3,
    pub max: IVec3,
    pub block_count: u64,
    pub rolled_back: bool,
}
