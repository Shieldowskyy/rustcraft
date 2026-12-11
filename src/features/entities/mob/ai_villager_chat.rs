//! Pairwise daytime villager-to-villager conversation coordinator.
//! Pairs nearby idle/strolling villagers, aligns them facing each other, and alternates `VillagerIdle` turns.

use crate::audio::SoundId;
use crate::core::math::{IVec3, Vec3};

use super::ai::next_rng_f32;
use super::ai_villager::is_door_block;
use super::kind::MobKind;
use super::state::Mob;
use super::MobWorldView;

fn is_near_door<W: MobWorldView + ?Sized>(world: &W, pos: Vec3) -> bool {
    let bx = pos.x.floor() as i32;
    let by = pos.y.floor() as i32;
    let bz = pos.z.floor() as i32;
    for dx in -1..=1 {
        for dz in -1..=1 {
            if is_door_block(world.get_block(IVec3::new(bx + dx, by, bz + dz))) {
                return true;
            }
        }
    }
    false
}

/// Coordinates pairwise villager-to-villager conversations during daytime: pairs face each other,
/// pause at comfortable distance, and exchange turn-based `VillagerIdle` voice cues & head nods.
pub(super) fn coordinate_villager_conversations<W: MobWorldView + ?Sized>(
    mobs: &mut [Mob],
    dt: f32,
    world: &W,
    rng: &mut u32,
) {
    let allow_social = world.is_daytime() && !world.is_thunderstorm();
    if !allow_social {
        for mob in mobs.iter_mut() {
            if mob.talk_partner_id.is_some() {
                mob.talk_partner_id = None;
                mob.talk_timer = 0.0;
            }
        }
        return;
    }

    // 1. Update active conversation pairs and terminate stale/interrupted ones.
    let len = mobs.len();
    for i in 0..len {
        let Some(partner_id) = mobs[i].talk_partner_id else {
            continue;
        };
        let partner_idx = mobs.iter().position(|m| m.id == partner_id);
        let Some(j) = partner_idx else {
            mobs[i].talk_partner_id = None;
            mobs[i].talk_timer = 0.0;
            continue;
        };
        if i > j {
            continue;
        }
        let valid = !mobs[i].is_dead
            && !mobs[j].is_dead
            && mobs[i].kind == MobKind::Villager
            && mobs[j].kind == MobKind::Villager
            && mobs[i].panic_timer <= 0.0
            && mobs[j].panic_timer <= 0.0
            && !mobs[i].in_water
            && !mobs[j].in_water
            && mobs[i].talk_partner_id == Some(mobs[j].id)
            && mobs[j].talk_partner_id == Some(mobs[i].id);

        let dx = mobs[j].pos.x - mobs[i].pos.x;
        let dz = mobs[j].pos.z - mobs[i].pos.z;
        let dist_sq = dx * dx + dz * dz;
        let dy = (mobs[j].pos.y - mobs[i].pos.y).abs();

        mobs[i].talk_timer = (mobs[i].talk_timer - dt).max(0.0);
        mobs[j].talk_timer = (mobs[j].talk_timer - dt).max(0.0);

        if !valid || dist_sq > 5.5 * 5.5 || dy > 2.0 || mobs[i].talk_timer <= 0.0 {
            let cd_i = 10.0 + next_rng_f32(rng) * 8.0;
            let cd_j = 10.0 + next_rng_f32(rng) * 8.0;
            mobs[i].talk_partner_id = None;
            mobs[i].talk_timer = 0.0;
            mobs[i].talk_cooldown = cd_i;
            mobs[i].head_yaw_offset = 0.0;
            mobs[j].talk_partner_id = None;
            mobs[j].talk_timer = 0.0;
            mobs[j].talk_cooldown = cd_j;
            mobs[j].head_yaw_offset = 0.0;
            continue;
        }

        let yaw_i = dx.atan2(dz);
        let yaw_j = (-dx).atan2(-dz);
        let approach = dist_sq > 2.3 * 2.3;
        mobs[i].target_yaw = yaw_i;
        mobs[j].target_yaw = yaw_j;
        mobs[i].ai_state_is_moving = approach;
        mobs[j].ai_state_is_moving = approach;

        for idx in [i, j] {
            mobs[idx].talk_turn_timer -= dt;
            if mobs[idx].talk_turn_timer <= 0.0 {
                mobs[idx].talk_turn_timer = 2.4 + next_rng_f32(rng) * 1.4;
                mobs[idx].head_yaw_offset = (next_rng_f32(rng) - 0.5) * 0.36;
                if !mobs[idx].is_silent() && mobs[idx].pending_sound.is_none() {
                    mobs[idx].pending_sound = Some(SoundId::VillagerIdle);
                }
            }
        }
    }

    // 2. Pair nearby idle/strolling villagers who are not inside a doorway or on cooldown.
    let mut eligible: Vec<usize> = Vec::new();
    for (idx, mob) in mobs.iter().enumerate() {
        if mob.kind == MobKind::Villager
            && !mob.is_dead
            && !mob.has_no_ai()
            && !mob.in_water
            && mob.panic_timer <= 0.0
            && mob.shelter_target.is_none()
            && mob.routine_door.is_none()
            && mob.opened_door.is_none()
            && mob.talk_partner_id.is_none()
            && mob.talk_cooldown <= 0.0
            && !is_near_door(world, mob.pos)
        {
            eligible.push(idx);
        }
    }

    let mut paired = vec![false; eligible.len()];
    for a_pos in 0..eligible.len() {
        if paired[a_pos] {
            continue;
        }
        let i = eligible[a_pos];
        let mut best_b: Option<(usize, f32)> = None;
        for b_pos in (a_pos + 1)..eligible.len() {
            if paired[b_pos] {
                continue;
            }
            let j = eligible[b_pos];
            let dx = mobs[j].pos.x - mobs[i].pos.x;
            let dz = mobs[j].pos.z - mobs[i].pos.z;
            let dy = (mobs[j].pos.y - mobs[i].pos.y).abs();
            let dist_sq = dx * dx + dz * dz;
            if dist_sq <= 3.8 * 3.8 && dy < 1.5 {
                let dist = dist_sq.sqrt().max(0.1);
                let eye_a = Vec3::new(mobs[i].pos.x, mobs[i].pos.y + 1.5, mobs[i].pos.z);
                let dir = Vec3::new(dx / dist, 0.0, dz / dist);
                let clear_los = world.raycast_camera_collision(eye_a, dir, dist) >= dist - 0.35;
                if clear_los && best_b.is_none_or(|(_, best_d)| dist_sq < best_d) {
                    best_b = Some((b_pos, dist_sq));
                }
            }
        }

        if let Some((b_pos, _)) = best_b {
            let j = eligible[b_pos];
            paired[a_pos] = true;
            paired[b_pos] = true;
            let duration = 4.5 + next_rng_f32(rng) * 4.0;
            let id_i = mobs[i].id;
            let id_j = mobs[j].id;
            let dx = mobs[j].pos.x - mobs[i].pos.x;
            let dz = mobs[j].pos.z - mobs[i].pos.z;

            mobs[i].talk_partner_id = Some(id_j);
            mobs[i].talk_timer = duration;
            mobs[i].talk_turn_timer = 0.35;
            mobs[i].target_yaw = dx.atan2(dz);
            mobs[i].ai_state_is_moving = dx * dx + dz * dz > 2.3 * 2.3;

            mobs[j].talk_partner_id = Some(id_i);
            mobs[j].talk_timer = duration;
            mobs[j].talk_turn_timer = 1.75;
            mobs[j].target_yaw = (-dx).atan2(-dz);
            mobs[j].ai_state_is_moving = dx * dx + dz * dz > 2.3 * 2.3;
        }
    }
}
