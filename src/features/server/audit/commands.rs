//! Komendy CoreProtect (`/co inspect`, `/co lookup`, `/co rollback`, `/co restore`, `/co undo`, `/co purge`, `/co status`).

use crate::core::math::IVec3;
use crate::features::world::DimensionId;

use super::super::core::ServerCore;
use super::query::{parse_co_filter, parse_duration_secs, query_records, AuditFilter};
use super::rollback::{execute_rollback, execute_undo, RollbackAction};
use super::store::current_unix_secs;

fn sender_origin(core: &ServerCore, sender_id: Option<u32>) -> Option<(DimensionId, IVec3)> {
    let pid = sender_id?;
    let p = core.players.get(&pid)?;
    Some((
        DimensionId::from_u8(p.dimension),
        IVec3::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32),
    ))
}

fn format_age(now_secs: u64, ts: u64) -> String {
    let diff = now_secs.saturating_sub(ts);
    if diff < 60 {
        format!("{diff}s")
    } else if diff < 3600 {
        format!("{}m", diff / 60)
    } else if diff < 86_400 {
        format!("{}h", diff / 3600)
    } else {
        format!("{}d", diff / 86_400)
    }
}

/// Dyspozytor komend `/co ...` (alias `/coreprotect`).
pub fn cmd_coreprotect(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str]) {
    let Some(sub) = args.first().map(|s| s.to_ascii_lowercase()) else {
        core.send_system(
            sender_id,
            "Usage: /co <inspect [x y z]|lookup|rollback|restore|undo|purge t:<30d>|status>",
        );
        return;
    };
    let rest = &args[1..];
    let origin = sender_origin(core, sender_id);
    let now = current_unix_secs();

    match sub.as_str() {
        "inspect" | "i" => {
            if rest.len() >= 3 {
                let (Ok(x), Ok(y), Ok(z)) = (
                    rest[0].parse::<i32>(),
                    rest[1].parse::<i32>(),
                    rest[2].parse::<i32>(),
                ) else {
                    core.send_system(sender_id, "Usage: /co inspect [x y z]");
                    return;
                };
                let dim = origin.map_or(DimensionId::Overworld, |(d, _)| d);
                inspect_block(core, sender_id, dim, IVec3::new(x, y, z), now);
            } else if let Some(pid) = sender_id {
                let enabled = if core.audit.inspect_players.contains(&pid) {
                    core.audit.inspect_players.remove(&pid);
                    false
                } else {
                    core.audit.inspect_players.insert(pid);
                    true
                };
                core.send_system(
                    sender_id,
                    format!(
                        "CoreProtect inspector {}.",
                        if enabled { "enabled" } else { "disabled" }
                    ),
                );
                if enabled {
                    if let Some((dim, pos)) = origin {
                        inspect_block(core, sender_id, dim, pos - IVec3::new(0, 1, 0), now);
                    }
                }
            } else {
                core.send_system(sender_id, "Usage from console: /co inspect <x> <y> <z>");
            }
        }
        "lookup" | "l" => {
            let filter = match parse_co_filter(rest, origin) {
                Ok(f) => f,
                Err(e) => {
                    core.send_system(sender_id, e);
                    return;
                }
            };
            let rows = query_records(&core.audit, &filter, now, filter.limit);
            if rows.is_empty() {
                core.send_system(sender_id, "No matching audit records found.");
                return;
            }
            let lines: Vec<String> = rows
                .into_iter()
                .map(|(_, r)| {
                    let rb = if r.rolled_back { " [rolled back]" } else { "" };
                    format!(
                        "{} ago | {} {} {:?}->{:?} at ({},{},{}){}",
                        format_age(now, r.timestamp_secs),
                        core.audit.actor_name(r.actor_idx),
                        r.cause.label(),
                        r.old_block,
                        r.new_block,
                        r.x,
                        r.y,
                        r.z,
                        rb
                    )
                })
                .collect();
            core.send_system(sender_id, format!("--- Audit Lookup ({} result(s)) ---", lines.len()));
            for line in lines {
                core.send_system(sender_id, line);
            }
        }
        "rollback" | "rb" | "restore" | "rs" => {
            let filter = match parse_co_filter(rest, origin) {
                Ok(f) => f,
                Err(e) => {
                    core.send_system(sender_id, e);
                    return;
                }
            };
            if filter.actor.is_none() && filter.max_age_secs.is_none() && filter.radius.is_none() {
                core.send_system(
                    sender_id,
                    "Specify at least one filter (u:<user>, t:<time>, or r:<radius>).",
                );
                return;
            }
            let action = if sub == "rollback" || sub == "rb" {
                RollbackAction::Rollback
            } else {
                RollbackAction::Restore
            };
            let summary = execute_rollback(core, sender_id, &filter, action);
            let verb = if action == RollbackAction::Rollback {
                "Rolled back"
            } else {
                "Restored"
            };
            core.send_system(
                sender_id,
                format!(
                    "{verb} {} change(s) ({} block(s) modified, op #{}). Use /co undo to revert.",
                    summary.matched, summary.applied, summary.op_id
                ),
            );
        }
        "undo" => match execute_undo(core, sender_id) {
            Ok(s) => core.send_system(
                sender_id,
                format!("Undid {} change(s) ({} block(s) modified).", s.matched, s.applied),
            ),
            Err(e) => core.send_system(sender_id, e),
        },
        "purge" => {
            let Some(age_arg) = rest.iter().find_map(|a| a.strip_prefix("t:")) else {
                core.send_system(sender_id, "Usage: /co purge t:<30d>");
                return;
            };
            let Some(age_secs) = parse_duration_secs(age_arg) else {
                core.send_system(sender_id, format!("Invalid duration '{age_arg}'."));
                return;
            };
            let removed = core.audit.purge_older_than(now.saturating_sub(age_secs));
            core.send_system(sender_id, format!("Purged {removed} audit record(s) older than {age_arg}."));
        }
        "status" => {
            core.send_system(
                sender_id,
                format!(
                    "Audit status: {} record(s), {} bulk op(s), {} actor(s), {} indexed chunk(s).",
                    core.audit.record_count(),
                    core.audit.bulk_op_count(),
                    core.audit.actor_count(),
                    core.audit.chunk_heatmap().len(),
                ),
            );
        }
        _ => core.send_system(sender_id, format!("Unknown /co subcommand '{sub}'.")),
    }
}

fn inspect_block(
    core: &mut ServerCore,
    sender_id: Option<u32>,
    dim: DimensionId,
    pos: IVec3,
    now: u64,
) {
    let filter = AuditFilter {
        exact_pos: Some((dim, pos)),
        limit: 10,
        ..AuditFilter::default()
    };
    let rows = query_records(&core.audit, &filter, now, 10);
    if rows.is_empty() {
        core.send_system(
            sender_id,
            format!("No history at ({}, {}, {}).", pos.x, pos.y, pos.z),
        );
        return;
    }
    let lines: Vec<String> = rows
        .into_iter()
        .map(|(_, r)| {
            let rb = if r.rolled_back { " [rolled back]" } else { "" };
            format!(
                "{} ago | {} {} {:?}->{:?}{}",
                format_age(now, r.timestamp_secs),
                core.audit.actor_name(r.actor_idx),
                r.cause.label(),
                r.old_block,
                r.new_block,
                rb
            )
        })
        .collect();
    core.send_system(
        sender_id,
        format!("--- Block ({}, {}, {}) History ---", pos.x, pos.y, pos.z),
    );
    for line in lines {
        core.send_system(sender_id, line);
    }
}
