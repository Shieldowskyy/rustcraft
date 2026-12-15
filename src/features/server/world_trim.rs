//! Szybkie usuwanie nieużywanych chunków (`/world trim`) na podstawie 76 KiB nagłówków `.rcr`.
//! Nie dekompresuje żadnych bloków podczas skanowania; automatycznie chroni regiony, kontenery, portale i aktywnych graczy.

use std::collections::HashSet;

use crate::features::world::region_file::{
    chunk_pos_from_index, compact_region_file, delete_chunk_slots, parse_region_file_name,
    read_region_header, ChunkFlags, REGION_CHUNKS, SECTOR_BYTES,
};
use crate::features::world::DimensionId;
use crate::platform::storage::{list_dir_files, read_file, write_file};

use super::core::ServerCore;
use super::persistence_regions::region_dir_path;

const TICKS_PER_SECOND: u64 = 20;

/// Parametry filtrowania i trybu wykonania operacji `/world trim`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrimOptions {
    pub dimension: Option<DimensionId>,
    pub max_inhabited_ticks: Option<u64>,
    pub require_no_edits: bool,
    pub outside_radius_chunks: Option<i32>,
    pub dry_run: bool,
    pub backup: bool,
    pub compact: bool,
}

impl TrimOptions {
    pub fn with_defaults() -> Self {
        Self {
            compact: true,
            ..Self::default()
        }
    }
}

/// Raport z operacji skanowania lub usuwania chunków.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrimReport {
    pub regions_scanned: usize,
    pub chunks_scanned: usize,
    pub chunks_matched: usize,
    pub chunks_trimmed: usize,
    pub skipped_protected: usize,
    pub entities_removed: usize,
    pub estimated_bytes: u64,
    pub reclaimed_bytes: u64,
    pub dry_run: bool,
}

/// Parsuje czas trwania (np. `30s`, `5m`, `2h`, `7d`, `600t` lub gołe ticki) na liczbę ticków serwera (20 Hz).
pub fn parse_duration_ticks(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let (num_str, mult) = if let Some(v) = s.strip_suffix('t') {
        (v, 1u64)
    } else if let Some(v) = s.strip_suffix('s') {
        (v, TICKS_PER_SECOND)
    } else if let Some(v) = s.strip_suffix('m') {
        (v, TICKS_PER_SECOND * 60)
    } else if let Some(v) = s.strip_suffix('h') {
        (v, TICKS_PER_SECOND * 3600)
    } else if let Some(v) = s.strip_suffix('d') {
        (v, TICKS_PER_SECOND * 86_400)
    } else {
        (s.as_str(), 1u64)
    };
    let n = num_str.parse::<u64>().ok()?;
    Some(n.saturating_mul(mult))
}

/// Parsuje argumenty podkomendy `/world trim ...` na strukturę `TrimOptions`.
pub fn parse_trim_args(args: &[&str]) -> Result<TrimOptions, String> {
    let mut opts = TrimOptions::with_defaults();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].to_ascii_lowercase().as_str() {
            "overworld" | "ow" | "0" => opts.dimension = Some(DimensionId::Overworld),
            "rether" | "nether" | "1" => opts.dimension = Some(DimensionId::Rether),
            "--no-edits" => opts.require_no_edits = true,
            "--dry-run" => opts.dry_run = true,
            "--backup" => opts.backup = true,
            "--no-compact" => opts.compact = false,
            "--inhabited" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "--inhabited requires a duration (e.g. 5m, 30s, 600t)".to_string())?;
                opts.max_inhabited_ticks = Some(
                    parse_duration_ticks(val)
                        .ok_or_else(|| format!("Invalid duration for --inhabited: '{val}'"))?,
                );
            }
            "--outside-radius" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "--outside-radius requires a chunk radius integer".to_string())?;
                let r = val
                    .parse::<i32>()
                    .map_err(|_| format!("Invalid radius for --outside-radius: '{val}'"))?;
                if r < 0 {
                    return Err("--outside-radius must be >= 0".to_string());
                }
                opts.outside_radius_chunks = Some(r);
            }
            other => {
                return Err(format!(
                    "Unknown /world trim option '{other}'. Usage: /world trim [overworld|rether] [--inhabited <5m>] [--no-edits] [--outside-radius <R>] [--dry-run] [--backup]"
                ));
            }
        }
        i += 1;
    }
    if opts.max_inhabited_ticks.is_none()
        && !opts.require_no_edits
        && opts.outside_radius_chunks.is_none()
    {
        return Err(
            "Specify at least one filter (--inhabited <5m>, --no-edits, or --outside-radius <R>)."
                .to_string(),
        );
    }
    Ok(opts)
}

fn collect_protected_chunks(core: &ServerCore) -> HashSet<(DimensionId, i32, i32)> {
    let mut protected = HashSet::new();
    for p in core.players.values() {
        if p.world_id <= 1 {
            for &(dim, cx, cz) in &p.loaded_chunks {
                protected.insert((dim, cx, cz));
            }
            let pdim = DimensionId::from_u8(p.dimension);
            protected.insert((pdim, (p.x.floor() as i32) >> 4, (p.z.floor() as i32) >> 4));
        }
    }
    for &(dim, pos) in core.sim.chests.keys() {
        protected.insert((dim, pos.x >> 4, pos.z >> 4));
    }
    for &(dim, pos) in core.sim.furnaces.keys() {
        protected.insert((dim, pos.x >> 4, pos.z >> 4));
    }
    for link in &core.portals {
        for frame in [&link.overworld, &link.rether] {
            protected.insert((frame.dimension, frame.origin.x >> 4, frame.origin.z >> 4));
        }
    }
    protected
}

/// Wykonuje skanowanie (lub fizyczne usunięcie + kompaktowanie) nieużywanych chunków w plikach `.rcr`.
pub fn trim_world_chunks(core: &mut ServerCore, opts: &TrimOptions) -> Result<TrimReport, String> {
    let root = core
        .world
        .persistence
        .directory_root()
        .ok_or_else(|| "World trimming requires directory-backed (.rcr) world storage.".to_string())?
        .to_path_buf();

    if !opts.dry_run {
        core.world.flush_pending_saves()?;
    }

    let protected = collect_protected_chunks(core);
    let spawn_cx = (core.config.spawn_pos.0.floor() as i32) >> 4;
    let spawn_cz = (core.config.spawn_pos.2.floor() as i32) >> 4;
    let dims: Vec<DimensionId> = match opts.dimension {
        Some(d) => vec![d],
        None => vec![DimensionId::Overworld, DimensionId::Rether],
    };

    let mut report = TrimReport {
        dry_run: opts.dry_run,
        ..TrimReport::default()
    };
    let mut trimmed_coords: HashSet<(DimensionId, i32, i32)> = HashSet::new();

    for dim in dims {
        let dir = region_dir_path(&root, dim);
        let files = list_dir_files(&dir)
            .map_err(|e| format!("Failed to scan region dir '{}': {e}", dir.display()))?;

        for path in files {
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some((rx, rz)) = parse_region_file_name(fname) else {
                continue;
            };
            let Some(header) = read_region_header(&path)? else {
                continue;
            };
            report.regions_scanned += 1;

            let mut to_delete: Vec<(usize, i32, i32)> = Vec::new();
            for idx in 0..REGION_CHUNKS {
                let slot = header.slots[idx];
                if slot.is_empty() {
                    continue;
                }
                report.chunks_scanned += 1;
                let meta = header.metas[idx];
                let cpos = chunk_pos_from_index(rx, rz, idx);

                if let Some(max_inh) = opts.max_inhabited_ticks {
                    if meta.inhabited_ticks >= max_inh {
                        continue;
                    }
                }
                if opts.require_no_edits && meta.has_player_edits() {
                    continue;
                }
                if let Some(r) = opts.outside_radius_chunks {
                    let dx = (cpos.x - spawn_cx).abs();
                    let dz = (cpos.z - spawn_cz).abs();
                    if dx <= r && dz <= r {
                        continue;
                    }
                }

                if meta.flags.contains(ChunkFlags::PROTECTED)
                    || protected.contains(&(dim, cpos.x, cpos.z))
                    || core.api.regions.chunk_intersects_any_region(dim, cpos.x, cpos.z)
                {
                    report.skipped_protected += 1;
                    continue;
                }

                report.chunks_matched += 1;
                report.estimated_bytes = report
                    .estimated_bytes
                    .saturating_add(u64::from(slot.sector_count()) * (SECTOR_BYTES as u64));
                to_delete.push((idx, cpos.x, cpos.z));
            }

            if !opts.dry_run && !to_delete.is_empty() {
                if opts.backup {
                    let bak_path = path.with_extension("rcr.bak");
                    let raw = read_file(&path)
                        .map_err(|e| format!("Failed reading '{}' for backup: {e}", path.display()))?;
                    write_file(&bak_path, &raw)
                        .map_err(|e| format!("Failed writing backup '{}': {e}", bak_path.display()))?;
                }
                let indices: Vec<usize> = to_delete.iter().map(|&(idx, _, _)| idx).collect();
                let removed = delete_chunk_slots(&path, &indices, true)?;
                report.chunks_trimmed += removed;
                for (_, cx, cz) in to_delete {
                    trimmed_coords.insert((dim, cx, cz));
                }
                if opts.compact {
                    let cstats = compact_region_file(&path)?;
                    report.reclaimed_bytes = report
                        .reclaimed_bytes
                        .saturating_add(cstats.reclaimed_bytes());
                }
            }
        }
    }

    if !opts.dry_run && !trimmed_coords.is_empty() {
        for &(dim, cx, cz) in &trimmed_coords {
            core.world.dim_map_mut(dim).remove(&(cx, cz));
        }
        let before_mobs = core.entities.overworld_mobs.mobs.len()
            + core.entities.rether_mobs.mobs.len();
        core.entities.overworld_mobs.mobs.retain(|m| {
            !trimmed_coords.contains(&(
                DimensionId::Overworld,
                (m.pos.x.floor() as i32) >> 4,
                (m.pos.z.floor() as i32) >> 4,
            ))
        });
        core.entities.rether_mobs.mobs.retain(|m| {
            !trimmed_coords.contains(&(
                DimensionId::Rether,
                (m.pos.x.floor() as i32) >> 4,
                (m.pos.z.floor() as i32) >> 4,
            ))
        });
        let before_items = core.entities.items.len();
        core.entities.items.retain(|it| {
            !trimmed_coords.contains(&(
                it.dimension,
                (it.pos.x.floor() as i32) >> 4,
                (it.pos.z.floor() as i32) >> 4,
            ))
        });
        let before_arrows = core.entities.arrows.len();
        core.entities.arrows.retain(|ar| {
            !trimmed_coords.contains(&(
                ar.dimension,
                (ar.pos.x.floor() as i32) >> 4,
                (ar.pos.z.floor() as i32) >> 4,
            ))
        });
        let after_mobs = core.entities.overworld_mobs.mobs.len()
            + core.entities.rether_mobs.mobs.len();
        report.entities_removed = (before_mobs - after_mobs)
            + (before_items - core.entities.items.len())
            + (before_arrows - core.entities.arrows.len());
    }

    Ok(report)
}

/// Obsługa komendy `/world trim ...` z czatu lub konsoli serwera.
pub(super) fn cmd_world(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str]) {
    let Some(sub) = args.first().map(|s| s.to_ascii_lowercase()) else {
        core.send_system(
            sender_id,
            "Usage: /world trim [overworld|rether] [--inhabited <5m>] [--no-edits] [--outside-radius <R>] [--dry-run] [--backup]",
        );
        return;
    };
    if sub != "trim" {
        core.send_system(sender_id, format!("Unknown /world subcommand '{sub}'. Try: /world trim"));
        return;
    }
    let opts = match parse_trim_args(&args[1..]) {
        Ok(o) => o,
        Err(err) => {
            core.send_system(sender_id, err);
            return;
        }
    };
    match trim_world_chunks(core, &opts) {
        Ok(rep) => {
            let mb = if rep.dry_run {
                rep.estimated_bytes as f64 / (1024.0 * 1024.0)
            } else {
                rep.reclaimed_bytes as f64 / (1024.0 * 1024.0)
            };
            if rep.dry_run {
                core.send_system(
                    sender_id,
                    format!(
                        "[DRY-RUN] Scanned {} chunk(s) in {} region(s): {} would be trimmed (~{:.2} MiB), {} protected/skipped.",
                        rep.chunks_scanned, rep.regions_scanned, rep.chunks_matched, mb, rep.skipped_protected
                    ),
                );
            } else {
                core.send_system(
                    sender_id,
                    format!(
                        "Trimmed {} chunk(s) across {} region(s) (reclaimed {:.2} MiB, {} protected/skipped, {} entities removed).",
                        rep.chunks_trimmed, rep.regions_scanned, mb, rep.skipped_protected, rep.entities_removed
                    ),
                );
            }
        }
        Err(err) => core.send_system(sender_id, format!("World trim failed: {err}")),
    }
}
