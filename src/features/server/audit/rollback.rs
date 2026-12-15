//! Silnik cofania (`rollback`), przywracania (`restore`) oraz `/co undo` w `ServerCore`.
//! Zmiany wykonywane są w poprawnej kolejności chronologicznej z przyczyną `ChangeCause::Rollback`.

use crate::core::coords::WorldPos;

use super::super::block_change::{BlockActor, ChangeCause};
use super::super::core::ServerCore;
use super::query::{query_records, AuditFilter};
use super::store::{current_unix_secs, UndoEntry};

const MAX_ROLLBACK_RECORDS: usize = 250_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackAction {
    Rollback,
    Restore,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RollbackSummary {
    pub op_id: u64,
    pub matched: usize,
    pub applied: usize,
}

/// Wykonuje cofnięcie (`Rollback`) lub ponowne nałożenie (`Restore`) wszystkich rekordów pasujących do filtra.
pub fn execute_rollback(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    base_filter: &AuditFilter,
    action: RollbackAction,
) -> RollbackSummary {
    let mut filter = base_filter.clone();
    filter.rolled_back = Some(action == RollbackAction::Restore);
    let now = current_unix_secs();

    let mut matched_indices: Vec<usize> = query_records(&core.audit, &filter, now, MAX_ROLLBACK_RECORDS)
        .into_iter()
        .map(|(idx, _)| idx)
        .collect();
    if action == RollbackAction::Restore {
        // Przywracanie idzie w kolejności chronologicznej (od najstarszej do najnowszej zmiany).
        matched_indices.reverse();
    }
    if matched_indices.is_empty() {
        return RollbackSummary::default();
    }

    let op_id = core.block_changes.alloc_op_id();
    let actor = sender_id.map_or(BlockActor::Console, BlockActor::Player);
    let mut applied = 0usize;
    let mut touched_indices = Vec::with_capacity(matched_indices.len());

    for idx in matched_indices {
        let rec = core.audit.records()[idx];
        let (target_block, target_meta) = match action {
            RollbackAction::Rollback => (rec.old_block, rec.old_meta),
            RollbackAction::Restore => (rec.new_block, rec.new_meta),
        };
        core.world
            .ensure_chunk_sync(rec.dim, rec.x >> 4, rec.z >> 4);
        let outcome = core.apply_block_change(
            u16::from(rec.dim.to_u8()),
            WorldPos(rec.pos()),
            target_block,
            target_meta,
            actor,
            ChangeCause::Rollback(op_id),
        );
        if outcome.is_applied() {
            applied += 1;
        }
        if let Some(rm) = core.audit.record_mut(idx) {
            rm.rolled_back = action == RollbackAction::Rollback;
            touched_indices.push(idx);
        }
    }

    let stack = core.audit.undo_stacks.entry(sender_id).or_default();
    if stack.len() >= 16 {
        stack.remove(0);
    }
    stack.push(UndoEntry {
        was_rollback: action == RollbackAction::Rollback,
        record_indices: touched_indices.clone(),
    });

    RollbackSummary {
        op_id,
        matched: touched_indices.len(),
        applied,
    }
}

/// Cofa ostatnią operację `/co rollback` lub `/co restore` wykonaną przez tego administratora (`/co undo`).
pub fn execute_undo(
    core: &mut ServerCore,
    sender_id: Option<u32>,
) -> Result<RollbackSummary, String> {
    let Some(entry) = core
        .audit
        .undo_stacks
        .get_mut(&sender_id)
        .and_then(Vec::pop)
    else {
        return Err("Nothing to undo.".to_string());
    };
    let op_id = core.block_changes.alloc_op_id();
    let actor = sender_id.map_or(BlockActor::Console, BlockActor::Player);
    let mut indices = entry.record_indices;
    indices.reverse();

    let mut applied = 0usize;
    for &idx in &indices {
        let Some(&rec) = core.audit.records().get(idx) else {
            continue;
        };
        let (target_block, target_meta) = if entry.was_rollback {
            (rec.new_block, rec.new_meta)
        } else {
            (rec.old_block, rec.old_meta)
        };
        core.world
            .ensure_chunk_sync(rec.dim, rec.x >> 4, rec.z >> 4);
        if core
            .apply_block_change(
                u16::from(rec.dim.to_u8()),
                WorldPos(rec.pos()),
                target_block,
                target_meta,
                actor,
                ChangeCause::Rollback(op_id),
            )
            .is_applied()
        {
            applied += 1;
        }
        if let Some(rm) = core.audit.record_mut(idx) {
            rm.rolled_back = !entry.was_rollback;
        }
    }
    Ok(RollbackSummary {
        op_id,
        matched: indices.len(),
        applied,
    })
}
