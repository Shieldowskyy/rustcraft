//! Priority Behavior Tree for `IronGolem` and `FallenGuardian` built on 3D voxel A* pathfinding.
//! Order: EscapeWater -> CombatDefend -> ReturnHome -> GuardPause -> FollowPatrol -> PickPatrol.

use std::f32::consts::PI;

use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;
use crate::features::world::CHUNK_SIZE_Y;

use super::ai::next_rng_f32;
use super::ai_villager::is_tile_indoors;
use super::behavior_tree::{bt_selector, BtContext, BtStatus, MobGoal};
use super::constants::{GOLEM_ENEMY_RANGE_SQ, HOSTILE_TARGET_RANGE_SQ, HOSTILE_TARGET_Y_RANGE};
use super::kind::MobKind;
use super::pathfinding::{
    find_nearest_dry_bank, find_voxel_path, node_stand_cost, PathAgent, PathStepResult,
};
use super::state::Mob;
use super::MobWorldView;

impl Mob {
    pub(super) fn tick_golem_behavior_tree<W: MobWorldView + ?Sized>(
        &mut self,
        ctx: &mut BtContext<'_, W>,
    ) {
        bt_selector(
            self,
            ctx,
            &[
                bt_golem_escape_water,
                bt_golem_combat_defend,
                bt_golem_return_home,
                bt_golem_guard_pause,
                bt_golem_follow_patrol,
                bt_golem_pick_patrol,
            ],
        );
    }
}

fn bt_golem_escape_water<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    if !mob.in_water {
        if matches!(mob.active_goal, MobGoal::EscapeWater { .. }) {
            mob.active_goal = MobGoal::Idle;
            mob.clear_path();
        }
        return BtStatus::Failure;
    }
    mob.clear_path();
    if let Some(bank) = find_nearest_dry_bank(ctx.world, mob.pos, 6) {
        mob.active_goal = MobGoal::EscapeWater { target: bank };
        mob.target_yaw = (bank.x - mob.pos.x).atan2(bank.z - mob.pos.z);
        mob.head_yaw_offset = 0.0;
        mob.ai_state_is_moving = true;
    } else {
        mob.ai_state_is_moving = false;
    }
    BtStatus::Running
}

fn bt_golem_combat_defend<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let target = if mob.kind == MobKind::IronGolem {
        let angry_player = (mob.player_anger_timer > 0.0).then_some(ctx.player_pos).flatten();
        match (mob.hostile_target_pos, angry_player) {
            (Some(h), Some(p)) => {
                let dh = (h.x - mob.pos.x).powi(2) + (h.z - mob.pos.z).powi(2);
                let dp = (p.x - mob.pos.x).powi(2) + (p.z - mob.pos.z).powi(2);
                if dp < dh { Some(p) } else { Some(h) }
            }
            (Some(h), None) => Some(h),
            (None, Some(p)) => Some(p),
            (None, None) => None,
        }
    } else {
        ctx.player_pos
    };

    let Some(target) = target else {
        if matches!(mob.active_goal, MobGoal::CombatChase { .. }) {
            mob.active_goal = MobGoal::Idle;
            mob.clear_path();
        }
        return BtStatus::Failure;
    };

    let dx = target.x - mob.pos.x;
    let dz = target.z - mob.pos.z;
    let dy = (target.y - mob.pos.y).abs();
    let dist_sq = dx * dx + dz * dz;
    let max_range_sq = if mob.kind == MobKind::IronGolem {
        GOLEM_ENEMY_RANGE_SQ.max(HOSTILE_TARGET_RANGE_SQ)
    } else {
        HOSTILE_TARGET_RANGE_SQ
    };
    if dist_sq >= max_range_sq || dy >= HOSTILE_TARGET_Y_RANGE {
        if matches!(mob.active_goal, MobGoal::CombatChase { .. }) {
            mob.active_goal = MobGoal::Idle;
            mob.clear_path();
        }
        return BtStatus::Failure;
    }

    mob.active_goal = MobGoal::CombatChase { target };
    mob.head_yaw_offset = 0.0;
    if dist_sq <= 1.55 * 1.55 {
        mob.clear_path();
        mob.target_yaw = dx.atan2(dz);
        mob.ai_state_is_moving = false;
        return BtStatus::Running;
    }

    // Replan A* route periodically while pursuing around obstacles, or charge directly when close.
    if dist_sq > 2.6 * 2.6 && (!mob.has_active_path() || mob.path_replan_timer <= 0.0) {
        let agent = PathAgent::for_mob(mob);
        if let Some(path) = find_voxel_path(ctx.world, mob.pos, target, agent, true) {
            mob.set_path(path);
        } else {
            mob.clear_path();
        }
        mob.path_replan_timer = 0.45;
    }

    if mob.has_active_path() {
        match mob.step_active_path(ctx.dt, ctx.world, 1.4, 0.9) {
            PathStepResult::Following => return BtStatus::Running,
            PathStepResult::Arrived | PathStepResult::Blocked => {}
        }
    }

    mob.target_yaw = dx.atan2(dz);
    mob.ai_state_is_moving = true;
    BtStatus::Running
}

fn bt_golem_return_home<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let Some(home) = mob.home_pos else {
        return BtStatus::Failure;
    };
    let leash_sq = if mob.kind == MobKind::FallenGuardian {
        22.0 * 22.0
    } else {
        24.0 * 24.0
    };
    let dx = home.x - mob.pos.x;
    let dz = home.z - mob.pos.z;
    let dist_sq = dx * dx + dz * dz;

    let returning = matches!(mob.active_goal, MobGoal::ReturnHome);
    if !returning && dist_sq <= leash_sq {
        return BtStatus::Failure;
    }
    if returning && dist_sq <= (leash_sq * 0.5) {
        mob.active_goal = MobGoal::Idle;
        mob.clear_path();
        return BtStatus::Failure;
    }

    mob.active_goal = MobGoal::ReturnHome;
    if !mob.has_active_path() && mob.path_replan_timer <= 0.0 {
        let agent = PathAgent::for_mob(mob);
        if let Some(path) = find_voxel_path(ctx.world, mob.pos, home, agent, true) {
            mob.set_path(path);
        }
        mob.path_replan_timer = 0.8;
    }

    if mob.has_active_path() {
        if mob.step_active_path(ctx.dt, ctx.world, 2.0, 1.2) == PathStepResult::Following {
            return BtStatus::Running;
        }
    }
    mob.target_yaw = dx.atan2(dz);
    mob.head_yaw_offset = 0.0;
    mob.ai_state_is_moving = true;
    BtStatus::Running
}

fn bt_golem_guard_pause<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let MobGoal::GuardPause { mut remaining } = mob.active_goal else {
        return BtStatus::Failure;
    };
    remaining -= ctx.dt;
    if remaining <= 0.0 {
        mob.active_goal = MobGoal::Idle;
        mob.head_yaw_offset = 0.0;
        return BtStatus::Failure;
    }
    mob.active_goal = MobGoal::GuardPause { remaining };
    mob.ai_state_is_moving = false;
    mob.ai_timer -= ctx.dt;
    if mob.ai_timer <= 0.0 {
        mob.head_yaw_offset = (next_rng_f32(ctx.rng) - 0.5) * 0.85;
        mob.ai_timer = 1.4 + next_rng_f32(ctx.rng) * 1.2;
    }
    BtStatus::Running
}

fn bt_golem_follow_patrol<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let MobGoal::Patrol { target } = mob.active_goal else {
        return BtStatus::Failure;
    };

    if !mob.has_active_path() {
        let agent = PathAgent::for_mob(mob);
        if let Some(path) = find_voxel_path(ctx.world, mob.pos, target, agent, false) {
            mob.set_path(path);
        } else {
            mob.active_goal = MobGoal::Idle;
            return BtStatus::Failure;
        }
    }

    match mob.step_active_path(ctx.dt, ctx.world, 1.2, 1.1) {
        PathStepResult::Following => BtStatus::Running,
        PathStepResult::Arrived => {
            mob.active_goal = MobGoal::GuardPause {
                remaining: 2.8 + next_rng_f32(ctx.rng) * 2.6,
            };
            mob.ai_state_is_moving = false;
            mob.ai_timer = 1.0;
            mob.head_yaw_offset = (next_rng_f32(ctx.rng) - 0.5) * 0.55;
            BtStatus::Success
        }
        PathStepResult::Blocked => {
            mob.active_goal = MobGoal::Idle;
            mob.patrol_angle = (mob.patrol_angle + 1.1) % (PI * 2.0);
            BtStatus::Failure
        }
    }
}

fn bt_golem_pick_patrol<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let Some(home) = mob.home_pos else {
        mob.ai_state_is_moving = false;
        return BtStatus::Success;
    };

    let (min_r, max_r) = if mob.kind == MobKind::FallenGuardian {
        (3.5_f32, 9.0_f32)
    } else {
        (3.5_f32, 11.5_f32)
    };
    let agent = PathAgent::for_mob(mob);
    let base_y = (mob.pos.y.floor() as i32).clamp(1, CHUNK_SIZE_Y - 4);
    mob.patrol_angle = (mob.patrol_angle + 0.78) % (PI * 2.0);

    // Sample candidate outdoor spots and commit only the first genuinely A*-reachable route.
    let mut candidates: Vec<(f32, Vec3)> = Vec::new();
    for attempt in 0..16 {
        let angle =
            mob.patrol_angle + (attempt as f32) * 0.42 + (next_rng_f32(ctx.rng) - 0.5) * 0.25;
        let ring = ((attempt % 4) as f32 + next_rng_f32(ctx.rng)) * 0.25;
        let radius = min_r + ring * (max_r - min_r);
        let cx = (home.x + angle.cos() * radius).floor() as i32;
        let cz = (home.z + angle.sin() * radius).floor() as i32;
        let dx = (cx as f32 + 0.5) - mob.pos.x;
        let dz = (cz as f32 + 0.5) - mob.pos.z;
        if dx * dx + dz * dz < 3.0 * 3.0 {
            continue;
        }
        for dy in [0, 1, -1, 2, -2] {
            let cy = base_y + dy;
            let voxel = IVec3::new(cx, cy, cz);
            if node_stand_cost(ctx.world, voxel, agent).is_some()
                && !is_tile_indoors(ctx.world, cx, cy, cz)
            {
                let floor = ctx.world.get_block(IVec3::new(cx, cy - 1, cz));
                let bonus = match floor {
                    BlockId::Cobblestone | BlockId::Gravel | BlockId::Sand | BlockId::Sandstone => {
                        1.0
                    }
                    BlockId::Grass | BlockId::Dirt | BlockId::Planks => 0.4,
                    _ => 0.0,
                };
                let score = bonus - (dy.abs() as f32) * 0.25 + next_rng_f32(ctx.rng) * 0.35;
                candidates.push((score, Vec3::new(cx as f32 + 0.5, cy as f32, cz as f32 + 0.5)));
                break;
            }
        }
    }

    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, wp) in candidates.into_iter().take(4) {
        if let Some(path) = find_voxel_path(ctx.world, mob.pos, wp, agent, false) {
            mob.active_goal = MobGoal::Patrol { target: wp };
            mob.set_path(path);
            let _ = mob.step_active_path(ctx.dt, ctx.world, 1.2, 1.1);
            return BtStatus::Running;
        }
    }

    // Boxed in or no reachable outdoor point right now: stand guard calmly instead of spinning.
    mob.active_goal = MobGoal::GuardPause { remaining: 2.0 };
    mob.clear_path();
    mob.ai_state_is_moving = false;
    mob.ai_timer = 1.0;
    BtStatus::Running
}
