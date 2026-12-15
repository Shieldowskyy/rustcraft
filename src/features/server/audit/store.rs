//! Indeksowany w RAM i asynchronicznie zapisywany magazyn audytu (`AuditLog`, format `RCAUD1`).
//! Indeksy `by_chunk` i `by_actor` zapewniają wyszukiwanie poniżej milisekundy oraz brak obciążenia ticka serwera.

use std::collections::{HashMap, HashSet};

use crate::core::math::IVec3;
use crate::features::world::DimensionId;

use super::super::block_change::{BlockChange, BulkBlockChange};
use super::record::{AuditCause, AuditRecord, BulkOpRecord, AUDIT_RECORD_BYTES};

const AUDIT_MAGIC: &[u8; 6] = b"RCAUD1";
const MAX_IN_MEMORY_RECORDS: usize = 500_000;

/// Zwraca bieżący czas Unix w sekundach (bez platformowego `#[cfg]`).
pub fn current_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Główny magazyn historii zmian bloków i operacji masowych w `ServerCore`.
#[derive(Default)]
pub struct AuditLog {
    actors: Vec<String>,
    actor_by_lower: HashMap<String, u32>,
    records: Vec<AuditRecord>,
    by_chunk: HashMap<(DimensionId, i32, i32), Vec<usize>>,
    by_actor: HashMap<u32, Vec<usize>>,
    bulk_ops: Vec<BulkOpRecord>,
    next_record_id: u64,
    pub dirty: bool,
    pub inspect_players: HashSet<u32>,
    pub undo_stacks: HashMap<Option<u32>, Vec<UndoEntry>>,
}

/// Wpis stosu `/co undo` dla pojedynczego administratora.
#[derive(Clone, Debug)]
pub struct UndoEntry {
    pub was_rollback: bool,
    pub record_indices: Vec<usize>,
}

impl AuditLog {
    pub fn new() -> Self {
        Self {
            next_record_id: 1,
            ..Self::default()
        }
    }

    pub fn intern_actor(&mut self, name: &str) -> u32 {
        let lower = name.trim().to_ascii_lowercase();
        if let Some(&idx) = self.actor_by_lower.get(&lower) {
            return idx;
        }
        let idx = self.actors.len() as u32;
        self.actors.push(name.to_string());
        self.actor_by_lower.insert(lower, idx);
        idx
    }

    pub fn find_actor_idx(&self, name: &str) -> Option<u32> {
        self.actor_by_lower
            .get(&name.trim().to_ascii_lowercase())
            .copied()
    }

    pub fn actor_name(&self, idx: u32) -> &str {
        self.actors
            .get(idx as usize)
            .map_or("#unknown", String::as_str)
    }

    pub fn record_count(&self) -> usize {
        self.records.len()
    }

    pub fn bulk_op_count(&self) -> usize {
        self.bulk_ops.len()
    }

    pub fn actor_count(&self) -> usize {
        self.actors.len()
    }

    pub fn records(&self) -> &[AuditRecord] {
        &self.records
    }

    pub fn bulk_ops(&self) -> &[BulkOpRecord] {
        &self.bulk_ops
    }

    pub(super) fn record_mut(&mut self, idx: usize) -> Option<&mut AuditRecord> {
        self.dirty = true;
        self.records.get_mut(idx)
    }

    pub(super) fn chunk_indices(&self, dim: DimensionId, cx: i32, cz: i32) -> Option<&[usize]> {
        self.by_chunk.get(&(dim, cx, cz)).map(Vec::as_slice)
    }

    pub(super) fn actor_indices(&self, actor_idx: u32) -> Option<&[usize]> {
        self.by_actor.get(&actor_idx).map(Vec::as_slice)
    }

    /// Rejestruje pojedynczą zmianę bloku z `BlockChangeBus` (O(1) w pamięci, zero I/O).
    pub fn record_block_change(&mut self, change: &BlockChange, actor_name: &str, now_secs: u64) {
        if change.world_id > 1 || change.cause.is_transient_signal() {
            return;
        }
        let actor_idx = self.intern_actor(actor_name);
        let id = self.next_record_id.max(1);
        self.next_record_id = id.wrapping_add(1);
        let op_id = match change.cause {
            super::super::block_change::ChangeCause::Edit(op)
            | super::super::block_change::ChangeCause::Rollback(op) => op as u32,
            _ => 0,
        };
        let rec = AuditRecord {
            id,
            timestamp_secs: now_secs,
            tick: change.tick,
            dim: change.dim,
            x: change.pos.x(),
            y: change.pos.y().clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            z: change.pos.z(),
            old_block: change.old_block,
            old_meta: change.old_meta,
            new_block: change.new_block,
            new_meta: change.new_meta,
            actor_idx,
            cause: AuditCause::from_change_cause(change.cause),
            op_id,
            rolled_back: false,
        };
        self.push_record(rec);
        self.dirty = true;
    }

    /// Rejestruje masową operację (WorldEdit / duży schemat / rollback).
    pub fn record_bulk_op(&mut self, bulk: &BulkBlockChange, actor_name: &str, now_secs: u64) {
        if bulk.world_id > 1 {
            return;
        }
        let actor_idx = self.intern_actor(actor_name);
        self.bulk_ops.push(BulkOpRecord {
            op_id: bulk.op_id as u32,
            timestamp_secs: now_secs,
            actor_idx,
            cause: AuditCause::from_change_cause(bulk.cause),
            dim: bulk.dim,
            min: bulk.min.as_ivec3(),
            max: bulk.max.as_ivec3(),
            block_count: bulk.block_count,
            rolled_back: false,
        });
        self.dirty = true;
    }

    fn push_record(&mut self, rec: AuditRecord) {
        if self.records.len() >= MAX_IN_MEMORY_RECORDS {
            let drop_n = MAX_IN_MEMORY_RECORDS / 10;
            self.records.drain(..drop_n);
            self.rebuild_indices();
        }
        let idx = self.records.len();
        let (cx, cz) = rec.chunk_coords();
        self.by_chunk
            .entry((rec.dim, cx, cz))
            .or_default()
            .push(idx);
        self.by_actor.entry(rec.actor_idx).or_default().push(idx);
        self.records.push(rec);
    }

    fn rebuild_indices(&mut self) {
        self.by_chunk.clear();
        self.by_actor.clear();
        for (idx, rec) in self.records.iter().enumerate() {
            let (cx, cz) = rec.chunk_coords();
            self.by_chunk
                .entry((rec.dim, cx, cz))
                .or_default()
                .push(idx);
            self.by_actor.entry(rec.actor_idx).or_default().push(idx);
        }
        self.undo_stacks.clear();
    }

    /// Usuwa rekordy starsze niż `cutoff_unix_secs` i przebudowuje indeksy (`/co purge`).
    pub fn purge_older_than(&mut self, cutoff_unix_secs: u64) -> usize {
        let before = self.records.len();
        self.records.retain(|r| r.timestamp_secs >= cutoff_unix_secs);
        self.bulk_ops.retain(|o| o.timestamp_secs >= cutoff_unix_secs);
        let removed = before - self.records.len();
        if removed > 0 {
            self.rebuild_indices();
            self.dirty = true;
        }
        removed
    }

    /// Zwraca mapę cieplną liczby zmian per chunk `(dim, cx, cz) -> count` (np. dla dashboardu profilera).
    pub fn chunk_heatmap(&self) -> Vec<(DimensionId, i32, i32, usize)> {
        let mut out: Vec<(DimensionId, i32, i32, usize)> = self
            .by_chunk
            .iter()
            .map(|(&(dim, cx, cz), v)| (dim, cx, cz, v.len()))
            .collect();
        out.sort_by(|a, b| b.3.cmp(&a.3));
        out
    }

    /// Serializuje log audytu do formatu binarnego `RCAUD1` (do zapisu w tle przez `SaveWorkerJob::AtomicFiles`).
    pub fn encode_snapshot(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(
            32 + self.actors.len() * 16
                + self.records.len() * AUDIT_RECORD_BYTES
                + self.bulk_ops.len() * 52,
        );
        buf.extend_from_slice(AUDIT_MAGIC);
        buf.extend_from_slice(&self.next_record_id.to_le_bytes());
        buf.extend_from_slice(&(self.actors.len() as u32).to_le_bytes());
        for a in &self.actors {
            let b = a.as_bytes();
            let len = b.len().min(u16::MAX as usize) as u16;
            buf.extend_from_slice(&len.to_le_bytes());
            buf.extend_from_slice(&b[..len as usize]);
        }
        buf.extend_from_slice(&(self.records.len() as u32).to_le_bytes());
        for rec in &self.records {
            buf.extend_from_slice(&rec.encode());
        }
        buf.extend_from_slice(&(self.bulk_ops.len() as u32).to_le_bytes());
        for op in &self.bulk_ops {
            buf.extend_from_slice(&op.op_id.to_le_bytes());
            buf.extend_from_slice(&op.timestamp_secs.to_le_bytes());
            buf.extend_from_slice(&op.actor_idx.to_le_bytes());
            buf.push(op.cause as u8);
            buf.push(op.dim.to_u8());
            buf.push(u8::from(op.rolled_back));
            for v in [
                op.min.x, op.min.y, op.min.z, op.max.x, op.max.y, op.max.z,
            ] {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            buf.extend_from_slice(&op.block_count.to_le_bytes());
        }
        buf
    }

    /// Odtwarza `AuditLog` wraz z indeksami z pliku `audit.rcl` (`RCAUD1`).
    pub fn decode_snapshot(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 18 || &bytes[..6] != AUDIT_MAGIC {
            return Err("invalid audit.rcl magic".to_string());
        }
        let mut off = 6usize;
        let rd_u32 = |b: &[u8], o: &mut usize| -> Option<u32> {
            let s = b.get(*o..*o + 4)?;
            *o += 4;
            Some(u32::from_le_bytes(s.try_into().ok()?))
        };
        let rd_i32 = |b: &[u8], o: &mut usize| -> Option<i32> {
            let s = b.get(*o..*o + 4)?;
            *o += 4;
            Some(i32::from_le_bytes(s.try_into().ok()?))
        };
        let rd_u64 = |b: &[u8], o: &mut usize| -> Option<u64> {
            let s = b.get(*o..*o + 8)?;
            *o += 8;
            Some(u64::from_le_bytes(s.try_into().ok()?))
        };

        let mut log = Self::new();
        log.next_record_id = rd_u64(bytes, &mut off).ok_or("truncated next_record_id")?;
        let actor_cnt = rd_u32(bytes, &mut off).ok_or("truncated actor_cnt")? as usize;
        for _ in 0..actor_cnt {
            let sl = bytes.get(off..off + 2).ok_or("truncated actor len")?;
            let len = u16::from_le_bytes([sl[0], sl[1]]) as usize;
            off += 2;
            let raw = bytes.get(off..off + len).ok_or("truncated actor str")?;
            off += len;
            let name = String::from_utf8_lossy(raw).into_owned();
            log.intern_actor(&name);
        }

        let rec_cnt = rd_u32(bytes, &mut off).ok_or("truncated rec_cnt")? as usize;
        log.records.reserve(rec_cnt.min(65536));
        for _ in 0..rec_cnt {
            let sl = bytes
                .get(off..off + AUDIT_RECORD_BYTES)
                .ok_or("truncated audit record")?;
            off += AUDIT_RECORD_BYTES;
            let rec = AuditRecord::decode(sl).ok_or("invalid audit record")?;
            log.push_record(rec);
        }

        if let Some(op_cnt) = rd_u32(bytes, &mut off) {
            for _ in 0..op_cnt {
                let op_id = rd_u32(bytes, &mut off).ok_or("truncated op_id")?;
                let timestamp_secs = rd_u64(bytes, &mut off).ok_or("truncated op ts")?;
                let actor_idx = rd_u32(bytes, &mut off).ok_or("truncated op actor")?;
                let cause = AuditCause::from_u8(*bytes.get(off).ok_or("truncated op cause")?);
                let dim = DimensionId::from_u8(*bytes.get(off + 1).ok_or("truncated op dim")?);
                let rolled_back = *bytes.get(off + 2).ok_or("truncated op rb")? != 0;
                off += 3;
                let min = IVec3::new(
                    rd_i32(bytes, &mut off).ok_or("truncated op min.x")?,
                    rd_i32(bytes, &mut off).ok_or("truncated op min.y")?,
                    rd_i32(bytes, &mut off).ok_or("truncated op min.z")?,
                );
                let max = IVec3::new(
                    rd_i32(bytes, &mut off).ok_or("truncated op max.x")?,
                    rd_i32(bytes, &mut off).ok_or("truncated op max.y")?,
                    rd_i32(bytes, &mut off).ok_or("truncated op max.z")?,
                );
                let block_count = rd_u64(bytes, &mut off).ok_or("truncated op block_count")?;
                log.bulk_ops.push(BulkOpRecord {
                    op_id,
                    timestamp_secs,
                    actor_idx,
                    cause,
                    dim,
                    min,
                    max,
                    block_count,
                    rolled_back,
                });
            }
        }
        log.dirty = false;
        Ok(log)
    }
}
