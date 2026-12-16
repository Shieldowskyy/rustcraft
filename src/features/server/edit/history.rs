//! Skompresowana historia cofania (`//undo`, `//redo`) oraz schowek (`//copy`, `//paste`, `//rotate`) dla WorldEdit.
//! Przechowuje wyłącznie skompresowane migawki dotkniętych chunków z limitem pamięci per gracz.

use std::collections::HashMap;
use std::io::{Read, Write};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::features::world::{DimensionId, Schematic, SchematicRotation, CHUNK_BLOCKS_LEN};

use super::brush_ops::BrushBinding;
use super::pattern::BlockMask;

const MAX_HISTORY_ENTRIES_PER_PLAYER: usize = 32;
const MAX_HISTORY_BYTES_PER_PLAYER: usize = 32 * 1024 * 1024;

/// Skompresowana migawka tablicy bloków jednego chunka (`32 KiB` -> zwykle `0.3–1.5 KiB`).
#[derive(Clone, Debug)]
pub struct CompressedChunkSnapshot {
    pub dim: DimensionId,
    pub cx: i32,
    pub cz: i32,
    pub compressed_blocks: Vec<u8>,
}

impl CompressedChunkSnapshot {
    pub fn capture(dim: DimensionId, cx: i32, cz: i32, blocks: &[u8]) -> Result<Self, String> {
        let mut enc = ZlibEncoder::new(Vec::with_capacity(512), Compression::fast());
        enc.write_all(blocks)
            .map_err(|e| format!("undo snapshot compress failed: {e}"))?;
        let compressed_blocks = enc
            .finish()
            .map_err(|e| format!("undo snapshot finish failed: {e}"))?;
        Ok(Self {
            dim,
            cx,
            cz,
            compressed_blocks,
        })
    }

    pub fn decode_blocks(&self) -> Result<Vec<u8>, String> {
        let mut dec = ZlibDecoder::new(self.compressed_blocks.as_slice());
        let mut out = Vec::with_capacity(CHUNK_BLOCKS_LEN);
        dec.read_to_end(&mut out)
            .map_err(|e| format!("undo snapshot decompress failed: {e}"))?;
        if out.len() != CHUNK_BLOCKS_LEN {
            return Err(format!(
                "corrupted undo snapshot length {} (expected {CHUNK_BLOCKS_LEN})",
                out.len()
            ));
        }
        Ok(out)
    }

    #[inline]
    pub fn byte_size(&self) -> usize {
        self.compressed_blocks.len()
    }
}

/// Pojedynczy wpis historii operacji WorldEdit dla stosów `undo`/`redo`.
#[derive(Clone, Debug)]
pub struct EditHistoryEntry {
    pub op_id: u64,
    pub label: String,
    pub chunks: Vec<CompressedChunkSnapshot>,
}

impl EditHistoryEntry {
    pub fn byte_size(&self) -> usize {
        self.chunks.iter().map(CompressedChunkSnapshot::byte_size).sum()
    }
}

/// Stan schowka pojedynczego gracza (schemat `RCSCHEM1` + aktualna rotacja).
#[derive(Clone, Debug)]
pub struct PlayerClipboard {
    pub schematic: Schematic,
    pub rotation: SchematicRotation,
}

/// Zbiorczy stan historii, schowków, pędzli (`//brush`) i masek globalnych (`//gmask`) w `ServerCore`.
#[derive(Default)]
pub struct EditState {
    undo_stacks: HashMap<Option<u32>, Vec<EditHistoryEntry>>,
    redo_stacks: HashMap<Option<u32>, Vec<EditHistoryEntry>>,
    pub clipboards: HashMap<Option<u32>, PlayerClipboard>,
    next_brush_id: u32,
    pub brushes: HashMap<u32, BrushBinding>,
    pub global_masks: HashMap<u32, BlockMask>,
}

impl EditState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn alloc_brush_id(&mut self) -> u32 {
        self.next_brush_id = self.next_brush_id.wrapping_add(1).max(1);
        while self.brushes.contains_key(&self.next_brush_id) {
            self.next_brush_id = self.next_brush_id.wrapping_add(1).max(1);
        }
        self.next_brush_id
    }

    pub fn push_undo(&mut self, actor: Option<u32>, entry: EditHistoryEntry) {
        self.redo_stacks.remove(&actor);
        let stack = self.undo_stacks.entry(actor).or_default();
        stack.push(entry);
        trim_stack(stack);
    }

    pub fn pop_undo(&mut self, actor: Option<u32>) -> Option<EditHistoryEntry> {
        self.undo_stacks.get_mut(&actor).and_then(Vec::pop)
    }

    pub fn push_redo(&mut self, actor: Option<u32>, entry: EditHistoryEntry) {
        let stack = self.redo_stacks.entry(actor).or_default();
        stack.push(entry);
        trim_stack(stack);
    }

    pub fn pop_redo(&mut self, actor: Option<u32>) -> Option<EditHistoryEntry> {
        self.redo_stacks.get_mut(&actor).and_then(Vec::pop)
    }

    pub fn push_undo_keep_redo(&mut self, actor: Option<u32>, entry: EditHistoryEntry) {
        let stack = self.undo_stacks.entry(actor).or_default();
        stack.push(entry);
        trim_stack(stack);
    }

    pub fn undo_depth(&self, actor: Option<u32>) -> usize {
        self.undo_stacks.get(&actor).map_or(0, Vec::len)
    }

    pub fn redo_depth(&self, actor: Option<u32>) -> usize {
        self.redo_stacks.get(&actor).map_or(0, Vec::len)
    }
}

fn trim_stack(stack: &mut Vec<EditHistoryEntry>) {
    while stack.len() > MAX_HISTORY_ENTRIES_PER_PLAYER {
        stack.remove(0);
    }
    let mut total: usize = stack.iter().map(EditHistoryEntry::byte_size).sum();
    while total > MAX_HISTORY_BYTES_PER_PLAYER && stack.len() > 1 {
        let removed = stack.remove(0);
        total = total.saturating_sub(removed.byte_size());
    }
}
