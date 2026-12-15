//! Parser filtrów CoreProtect (`u:`, `t:`, `r:`, `a:`, `b:`) oraz szybki silnik zapytań po indeksach `AuditLog`.

use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::DimensionId;

use super::record::{AuditCause, AuditRecord};
use super::store::AuditLog;

/// Kryteria wyszukiwania dla `/co lookup`, `/co inspect`, `/co rollback` i `/co restore`.
#[derive(Clone, Debug, Default)]
pub struct AuditFilter {
    pub actor: Option<String>,
    pub max_age_secs: Option<u64>,
    pub center: Option<(DimensionId, IVec3)>,
    pub radius: Option<i32>,
    pub exact_pos: Option<(DimensionId, IVec3)>,
    pub cause: Option<AuditCause>,
    pub block: Option<BlockId>,
    pub rolled_back: Option<bool>,
    pub limit: usize,
}

/// Parsuje czas (np. `30s`, `15m`, `2h`, `7d`) na liczbę sekund.
pub fn parse_duration_secs(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let (num_str, mult) = if let Some(v) = s.strip_suffix('s') {
        (v, 1u64)
    } else if let Some(v) = s.strip_suffix('m') {
        (v, 60u64)
    } else if let Some(v) = s.strip_suffix('h') {
        (v, 3600u64)
    } else if let Some(v) = s.strip_suffix('d') {
        (v, 86_400u64)
    } else {
        (s.as_str(), 1u64)
    };
    let n = num_str.parse::<u64>().ok()?;
    Some(n.saturating_mul(mult))
}

fn parse_block_name(raw: &str) -> Option<BlockId> {
    let needle = raw.trim().to_ascii_lowercase().replace(['_', ' '], "");
    for id in 0..=255u8 {
        let b = BlockId::from_u8(id);
        let cand = format!("{b:?}").to_ascii_lowercase();
        if cand == needle {
            return Some(b);
        }
    }
    None
}

/// Parsuje parametry w formacie CoreProtect (`u:<nick> t:<2h> r:<50> a:<break|place|...> b:<blok>`).
pub fn parse_co_filter(
    args: &[&str],
    origin: Option<(DimensionId, IVec3)>,
) -> Result<AuditFilter, String> {
    let mut filter = AuditFilter {
        center: origin,
        limit: 15,
        ..AuditFilter::default()
    };
    for &arg in args {
        if let Some(u) = arg.strip_prefix("u:").or_else(|| arg.strip_prefix("user:")) {
            if u.is_empty() {
                return Err("u: requires a player or actor name".to_string());
            }
            filter.actor = Some(u.to_string());
        } else if let Some(t) = arg.strip_prefix("t:").or_else(|| arg.strip_prefix("time:")) {
            filter.max_age_secs = Some(
                parse_duration_secs(t)
                    .ok_or_else(|| format!("Invalid duration '{t}' (use e.g. 30m, 2h, 7d)"))?,
            );
        } else if let Some(r) = arg.strip_prefix("r:").or_else(|| arg.strip_prefix("radius:")) {
            if r.eq_ignore_ascii_case("#global") || r.eq_ignore_ascii_case("global") {
                filter.radius = None;
            } else {
                let rad = r
                    .parse::<i32>()
                    .map_err(|_| format!("Invalid radius '{r}'"))?;
                if rad < 0 {
                    return Err("Radius must be >= 0".to_string());
                }
                filter.radius = Some(rad);
            }
        } else if let Some(a) = arg.strip_prefix("a:").or_else(|| arg.strip_prefix("action:")) {
            filter.cause = Some(
                AuditCause::parse_label(a)
                    .ok_or_else(|| format!("Unknown action '{a}' (break, place, explosion, fluid, edit, script)"))?,
            );
        } else if let Some(b) = arg.strip_prefix("b:").or_else(|| arg.strip_prefix("block:")) {
            filter.block = Some(
                parse_block_name(b).ok_or_else(|| format!("Unknown block '{b}'"))?,
            );
        } else if let Some(l) = arg.strip_prefix("limit:") {
            filter.limit = l
                .parse::<usize>()
                .map_err(|_| format!("Invalid limit '{l}'"))?
                .clamp(1, 100);
        } else {
            return Err(format!(
                "Unknown filter '{arg}'. Use u:<user> t:<time> r:<radius> a:<action> b:<block>."
            ));
        }
    }
    Ok(filter)
}

fn matches_record(
    rec: &AuditRecord,
    filter: &AuditFilter,
    actor_idx: Option<u32>,
    min_ts: Option<u64>,
) -> bool {
    if let Some(expected_actor) = actor_idx {
        if rec.actor_idx != expected_actor {
            return false;
        }
    }
    if let Some(ts) = min_ts {
        if rec.timestamp_secs < ts {
            return false;
        }
    }
    if let Some(rb) = filter.rolled_back {
        if rec.rolled_back != rb {
            return false;
        }
    }
    if let Some(cause) = filter.cause {
        if rec.cause != cause {
            return false;
        }
    }
    if let Some(blk) = filter.block {
        if rec.old_block != blk && rec.new_block != blk {
            return false;
        }
    }
    if let Some((edim, epos)) = filter.exact_pos {
        if rec.dim != edim || rec.pos() != epos {
            return false;
        }
    } else if let (Some((cdim, cpos)), Some(rad)) = (filter.center, filter.radius) {
        if rec.dim != cdim {
            return false;
        }
        let dx = (rec.x - cpos.x).abs();
        let dy = (rec.y as i32 - cpos.y).abs();
        let dz = (rec.z - cpos.z).abs();
        if dx > rad || dy > rad || dz > rad {
            return false;
        }
    }
    true
}

/// Zwraca pasujące indeksy i referencje rekordów w kolejności od najnowszych do najstarszych.
pub fn query_records<'a>(
    log: &'a AuditLog,
    filter: &AuditFilter,
    now_secs: u64,
    max_results: usize,
) -> Vec<(usize, &'a AuditRecord)> {
    let actor_idx = if let Some(ref name) = filter.actor {
        let Some(idx) = log.find_actor_idx(name) else {
            return Vec::new();
        };
        Some(idx)
    } else {
        None
    };
    let min_ts = filter.max_age_secs.map(|age| now_secs.saturating_sub(age));
    let mut results = Vec::new();

    // Szybka ścieżka 1: konkretny blok (np. `/co inspect`) -> jeden kubełek chunka!
    if let Some((dim, pos)) = filter.exact_pos {
        if let Some(indices) = log.chunk_indices(dim, pos.x >> 4, pos.z >> 4) {
            for &idx in indices.iter().rev() {
                let rec = &log.records()[idx];
                if matches_record(rec, filter, actor_idx, min_ts) {
                    results.push((idx, rec));
                    if results.len() >= max_results {
                        break;
                    }
                }
            }
        }
        return results;
    }

    // Szybka ścieżka 2: konkretny aktor -> indeks `by_actor`!
    if let Some(aidx) = actor_idx {
        if let Some(indices) = log.actor_indices(aidx) {
            for &idx in indices.iter().rev() {
                let rec = &log.records()[idx];
                if matches_record(rec, filter, Some(aidx), min_ts) {
                    results.push((idx, rec));
                    if results.len() >= max_results {
                        break;
                    }
                }
            }
        }
        return results;
    }

    // Szybka ścieżka 3: mały promień (`r <= 64`) -> skan tylko przeciętych kubełków chunków!
    if let (Some((dim, center)), Some(rad)) = (filter.center, filter.radius) {
        if rad <= 64 {
            let mut candidates: Vec<usize> = Vec::new();
            for cx in ((center.x - rad) >> 4)..=((center.x + rad) >> 4) {
                for cz in ((center.z - rad) >> 4)..=((center.z + rad) >> 4) {
                    if let Some(indices) = log.chunk_indices(dim, cx, cz) {
                        candidates.extend_from_slice(indices);
                    }
                }
            }
            candidates.sort_unstable_by(|a, b| b.cmp(a));
            for idx in candidates {
                let rec = &log.records()[idx];
                if matches_record(rec, filter, None, min_ts) {
                    results.push((idx, rec));
                    if results.len() >= max_results {
                        break;
                    }
                }
            }
            return results;
        }
    }

    // Ogólny skan od najnowszych z wczesnym zatrzymaniem po `min_ts`.
    for (idx, rec) in log.records().iter().enumerate().rev() {
        if let Some(ts) = min_ts {
            if rec.timestamp_secs < ts {
                break;
            }
        }
        if matches_record(rec, filter, None, min_ts) {
            results.push((idx, rec));
            if results.len() >= max_results {
                break;
            }
        }
    }
    results
}
