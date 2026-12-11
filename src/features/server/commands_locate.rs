//! Obsługa komendy `/locate <biome|structure> <nazwa>`, bezpiecznego linku TP z zapasem wysokości
//! oraz rozłożonego na ticki wyszukiwania biomów (`tick_locate_jobs`). Brak platformowych `#[cfg]`.

use crate::core::i18n::t_fmt;
use crate::features::world::{
    get_biome_at, get_height_at, locate_nearest_structure, BiomeQuery, BiomeSearchJob,
    BiomeSearchStep, DimensionId, StructureKind, CHUNK_SIZE_Y, DEFAULT_BIOME_RADIUS_BLOCKS,
    DEFAULT_STRUCTURE_RADIUS_CHUNKS,
};

use super::core::ServerCore;

pub(super) const LOCATE_COOLDOWN_SECS: f64 = 3.0;
pub(super) const BIOME_SAMPLES_PER_TICK: usize = 512;
const MAX_SAFE_TP_Y: i32 = CHUNK_SIZE_Y - 4;

#[derive(Clone, Debug)]
pub(super) struct ActiveLocateJob {
    pub job: BiomeSearchJob,
    pub label: String,
}

fn dimension_label(dim: DimensionId) -> &'static str {
    match dim {
        DimensionId::Overworld => "Overworld",
        DimensionId::Rether => "Rether",
    }
}

fn surface_height_at(x: i32, z: i32, seed: u32) -> i32 {
    let (biome, cont) = get_biome_at(x, z, seed);
    get_height_at(x, z, seed, biome, cont)
}

/// Computes a safe teleport Y above the located structure (or inside Rether cavern headroom)
/// so clicking the `/locate` link never embeds the player inside walls, roofs, masts, or bedrock.
fn safe_structure_tp_y(
    kind: StructureKind,
    x: i32,
    reported_y: Option<i32>,
    z: i32,
    seed: u32,
) -> i32 {
    let base_y = reported_y.unwrap_or_else(|| surface_height_at(x, z, seed));
    match kind {
        // 4x4 Overworld Castle keep spires reach `base_y + 25`
        StructureKind::Castle => (base_y + 28).min(MAX_SAFE_TP_Y),
        // 3x1 Grand Galleon main mast pennant reaches `sea_y + 25` (`reported_y + 23`)
        StructureKind::Galleon => (base_y + 26).min(MAX_SAFE_TP_Y),
        // Shipwreck broken mast reaches ~8 blocks above sea level (`y = 20`)
        StructureKind::Shipwreck => (base_y + 14).min(MAX_SAFE_TP_Y),
        // 2x2 Grand Ruins bell tower / ziggurat reach ~13 blocks above `base_y`
        StructureKind::GrandRuin => (base_y.max(20) + 18).min(MAX_SAFE_TP_Y),
        // Floating Island AlpineCrag / CherryTerrace trees reach ~10 blocks above `top_y`
        StructureKind::FloatingIsland => (base_y + 14).min(MAX_SAFE_TP_Y),
        // Submerged Coral Ruin (`y = 4..12`) -> arrive cleanly above ocean level (`y = 20`)
        StructureKind::CoralRuin => (base_y.max(20) + 6).min(MAX_SAFE_TP_Y),
        // Underground Overworld structures -> arrive above surface terrain directly overhead
        StructureKind::Mineshaft
        | StructureKind::UndergroundCrypt
        | StructureKind::CavernShrine
        | StructureKind::CaveDungeon => {
            (surface_height_at(x, z, seed).max(20) + 12).min(MAX_SAFE_TP_Y)
        }
        // Rether Fortress crossroads hub has open vaulted interior `by + 1 ..= by + 8` under solid roof
        StructureKind::RetherFortress => (base_y + 4).clamp(20, 90),
        // Rether Castle (`reported_y = by + 9`) has summit pillars at `by + 32` and carved cavern ceiling at `by + 40`
        StructureKind::RetherCastle => (base_y + 27).clamp(24, 90),
        // Village & single-chunk surface ruins/towers (max ~12 blocks above terrain)
        _ => (base_y.max(20) + 18).min(MAX_SAFE_TP_Y),
    }
}

/// Computes a safe teleport Y for a located biome with generous clearance over terrain, ocean, and canopies.
fn safe_biome_tp_y(dim: DimensionId, x: i32, z: i32, seed: u32) -> i32 {
    match dim {
        DimensionId::Overworld => (surface_height_at(x, z, seed).max(20) + 18).min(MAX_SAFE_TP_Y),
        // Rether lava sea is at `y = 14` and solid roof starts near `y = 96`; mid-cavern height avoids both.
        DimensionId::Rether => 56,
    }
}

fn send_tp_link(core: &mut ServerCore, target: Option<u32>, x: i32, tp_y: i32, z: i32) {
    if target.is_none() {
        return;
    }
    let link = format!("[[TP {x} {tp_y} {z}|/tp {x} {tp_y} {z}]]");
    core.send_system(target, t_fmt("cmd.locate.tp_link", &[&link]));
}

pub(super) fn cmd_locate(core: &mut ServerCore, sender_id: Option<u32>, args: &[&str]) {
    if args.len() < 2 {
        core.send_system(sender_id, t_fmt("cmd.locate.usage", &[]));
        return;
    }

    if let Some(pid) = sender_id {
        if let Some(&until) = core.locate_cooldowns.get(&pid) {
            if core.sim_time < until {
                let rem = format!("{:.1}", (until - core.sim_time).max(0.1));
                core.send_system(sender_id, t_fmt("cmd.locate.cooldown", &[&rem]));
                return;
            }
        }
    }

    let (origin_x, origin_z, dim) = match sender_id {
        Some(pid) => match core.players.get(&pid) {
            Some(p) => (
                p.x.floor() as i32,
                p.z.floor() as i32,
                DimensionId::from_u8(p.dimension),
            ),
            None => return,
        },
        None => (
            core.config.spawn_pos.0.floor() as i32,
            core.config.spawn_pos.2.floor() as i32,
            DimensionId::Overworld,
        ),
    };

    let category = args[0].to_ascii_lowercase();
    let target_raw = args[1];

    match category.as_str() {
        "structure" | "struct" => {
            let Some(kind) = StructureKind::parse(target_raw) else {
                core.send_system(
                    sender_id,
                    t_fmt("cmd.locate.unknown_structure", &[target_raw]),
                );
                return;
            };
            if kind.dimension() != dim {
                core.send_system(
                    sender_id,
                    t_fmt(
                        "cmd.locate.wrong_dim_structure",
                        &[kind.id(), dimension_label(dim)],
                    ),
                );
                return;
            }
            if let Some(pid) = sender_id {
                core.locate_cooldowns
                    .insert(pid, core.sim_time + LOCATE_COOLDOWN_SECS);
            }
            let max_blocks = DEFAULT_STRUCTURE_RADIUS_CHUNKS * 16;
            if let Some(pt) = locate_nearest_structure(
                dim,
                origin_x,
                origin_z,
                core.world.seed,
                kind,
                DEFAULT_STRUCTURE_RADIUS_CHUNKS,
            ) {
                let x_s = pt.x.to_string();
                let y_s = pt.y.map_or_else(|| "~".to_string(), |v| v.to_string());
                let z_s = pt.z.to_string();
                let dist_s = (pt.distance.round() as i32).to_string();
                core.send_system(
                    sender_id,
                    t_fmt(
                        "cmd.locate.found_structure",
                        &[kind.id(), &x_s, &y_s, &z_s, &dist_s],
                    ),
                );
                let tp_y = safe_structure_tp_y(kind, pt.x, pt.y, pt.z, core.world.seed);
                send_tp_link(core, sender_id, pt.x, tp_y, pt.z);
            } else {
                let rad_s = max_blocks.to_string();
                core.send_system(
                    sender_id,
                    t_fmt("cmd.locate.not_found_structure", &[kind.id(), &rad_s]),
                );
            }
        }
        "biome" => {
            let Some(query) = BiomeQuery::parse(target_raw) else {
                core.send_system(sender_id, t_fmt("cmd.locate.unknown_biome", &[target_raw]));
                return;
            };
            if query.dimension() != dim {
                core.send_system(
                    sender_id,
                    t_fmt(
                        "cmd.locate.wrong_dim_biome",
                        &[query.id(), dimension_label(dim)],
                    ),
                );
                return;
            }
            if let Some(pid) = sender_id {
                core.locate_cooldowns
                    .insert(pid, core.sim_time + LOCATE_COOLDOWN_SECS);
            }

            let mut job = BiomeSearchJob::new(
                dim,
                query,
                core.world.seed,
                origin_x,
                origin_z,
                DEFAULT_BIOME_RADIUS_BLOCKS,
            );
            // Run one initial slice immediately so nearby biomes respond on the same tick.
            match job.step(BIOME_SAMPLES_PER_TICK) {
                BiomeSearchStep::Found(pt) => {
                    send_biome_found(core, sender_id, dim, query.id(), pt.x, pt.z, pt.distance);
                }
                BiomeSearchStep::NotFound { radius_blocks } => {
                    let rad_s = radius_blocks.to_string();
                    core.send_system(
                        sender_id,
                        t_fmt("cmd.locate.not_found_biome", &[query.id(), &rad_s]),
                    );
                }
                BiomeSearchStep::InProgress => {
                    core.send_system(
                        sender_id,
                        t_fmt("cmd.locate.searching_biome", &[query.id()]),
                    );
                    core.active_locate_jobs.insert(
                        sender_id,
                        ActiveLocateJob {
                            job,
                            label: query.id().to_string(),
                        },
                    );
                }
            }
        }
        _ => {
            core.send_system(sender_id, t_fmt("cmd.locate.usage", &[]));
        }
    }
}

pub(super) fn tick_locate_jobs(core: &mut ServerCore) {
    if core.active_locate_jobs.is_empty() {
        return;
    }
    let keys: Vec<Option<u32>> = core.active_locate_jobs.keys().copied().collect();
    let mut finished = Vec::new();

    for key in keys {
        if let Some(pid) = key {
            if !core.players.contains_key(&pid) {
                finished.push((key, None));
                continue;
            }
        }
        if let Some(active) = core.active_locate_jobs.get_mut(&key) {
            let dim = active.job.dim;
            match active.job.step(BIOME_SAMPLES_PER_TICK) {
                BiomeSearchStep::InProgress => {}
                BiomeSearchStep::Found(pt) => {
                    finished.push((
                        key,
                        Some(Ok((dim, active.label.clone(), pt.x, pt.z, pt.distance))),
                    ));
                }
                BiomeSearchStep::NotFound { radius_blocks } => {
                    finished.push((key, Some(Err((active.label.clone(), radius_blocks)))));
                }
            }
        }
    }

    for (key, outcome) in finished {
        core.active_locate_jobs.remove(&key);
        match outcome {
            Some(Ok((dim, label, x, z, dist))) => {
                send_biome_found(core, key, dim, &label, x, z, dist);
            }
            Some(Err((label, radius_blocks))) => {
                let rad_s = radius_blocks.to_string();
                core.send_system(key, t_fmt("cmd.locate.not_found_biome", &[&label, &rad_s]));
            }
            None => {}
        }
    }
}

fn send_biome_found(
    core: &mut ServerCore,
    target: Option<u32>,
    dim: DimensionId,
    label: &str,
    x: i32,
    z: i32,
    distance: f32,
) {
    let x_s = x.to_string();
    let z_s = z.to_string();
    let dist_s = (distance.round() as i32).to_string();
    core.send_system(
        target,
        t_fmt("cmd.locate.found_biome", &[label, &x_s, &z_s, &dist_s]),
    );
    let tp_y = safe_biome_tp_y(dim, x, z, core.world.seed);
    send_tp_link(core, target, x, tp_y, z);
}
