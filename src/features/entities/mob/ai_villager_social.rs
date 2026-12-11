//! Priority Behavior Tree for `Villager`: water escape, panic, night/storm shelter,
//! player interaction, conversations, leash return, and profession/afternoon A* routines.

use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;
use crate::features::player::trading::VillagerProfession;
use crate::features::world::CHUNK_SIZE_Y;

use super::ai::next_rng_f32;
use super::ai_villager::{is_door_block, is_tile_indoors};
use super::behavior_tree::{bt_selector, BtContext, BtStatus, MobGoal};
use super::pathfinding::{
    find_nearest_dry_bank, find_voxel_path, node_stand_cost, PathAgent, PathStepResult,
};
use super::state::Mob;
use super::MobWorldView;

const AFTERNOON_GATHER_FRACTION: f32 = 0.58;

impl Mob {
    /// Ticks the villager priority Behavior Tree. Returns `false` only when falling back
    /// to an in-flight pre-scheduled walk (e.g. freshly spawned mobs before initial routine timer).
    pub(super) fn tick_villager_behavior_tree<W: MobWorldView + ?Sized>(
        &mut self,
        ctx: &mut BtContext<'_, W>,
    ) -> bool {
        bt_selector(
            self,
            ctx,
            &[
                bt_villager_escape_water,
                bt_villager_panic_flee,
                bt_villager_shelter,
                bt_villager_player_interact,
                bt_villager_conversation,
                bt_villager_return_home,
                bt_villager_daytime_routine,
            ],
        )
        .is_handled()
    }
}

fn bt_villager_escape_water<W: MobWorldView + ?Sized>(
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
    mob.talk_partner_id = None;
    mob.talk_timer = 0.0;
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

fn bt_villager_panic_flee<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    _ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    if mob.panic_timer <= 0.0 {
        return BtStatus::Failure;
    }
    mob.clear_path();
    mob.talk_partner_id = None;
    mob.talk_timer = 0.0;
    mob.active_goal = MobGoal::Idle;
    // Delegate panicked zig-zag sprint to `update_idle_or_panic_wander`.
    BtStatus::Failure
}

fn bt_villager_shelter<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let needs_shelter = !ctx.world.is_daytime() || ctx.world.is_thunderstorm();
    if !needs_shelter {
        if matches!(
            mob.active_goal,
            MobGoal::Shelter { .. } | MobGoal::ShelteredIndoors
        ) {
            mob.active_goal = MobGoal::Idle;
            mob.clear_path();
            mob.routine_timer = 0.0;
        }
        mob.shelter_target = None;
        mob.shelter_door = None;
        return BtStatus::Failure;
    }

    mob.talk_partner_id = None;
    mob.talk_timer = 0.0;
    mob.routine_target = None;
    mob.routine_door = None;

    let clear_of_door = mob.shelter_door.is_none_or(|d| {
        let dx = mob.pos.x - (d.x as f32 + 0.5);
        let dz = mob.pos.z - (d.z as f32 + 0.5);
        dx * dx + dz * dz > 1.35 * 1.35
    });
    if mob.is_indoors(ctx.world) && clear_of_door {
        mob.active_goal = MobGoal::ShelteredIndoors;
        mob.clear_path();
        mob.ai_state_is_moving = false;
        return BtStatus::Running;
    }

    mob.shelter_search_timer = (mob.shelter_search_timer - ctx.dt).max(0.0);
    if mob.shelter_target.is_none() || (!mob.has_active_path() && mob.shelter_search_timer <= 0.0) {
        if let Some((door, interior)) = mob.find_nearest_house_shelter(ctx.world) {
            mob.shelter_door = door;
            mob.shelter_target = Some(interior);
            mob.active_goal = MobGoal::Shelter { door, interior };
            let agent = PathAgent::for_mob(mob);
            if let Some(path) = find_voxel_path(ctx.world, mob.pos, interior, agent, true) {
                mob.set_path(path);
            }
        } else {
            mob.shelter_door = None;
            mob.shelter_target = None;
            mob.clear_path();
        }
        mob.shelter_search_timer = 1.0;
    }

    let Some(interior) = mob.shelter_target else {
        return BtStatus::Failure;
    };
    mob.active_goal = MobGoal::Shelter {
        door: mob.shelter_door,
        interior,
    };

    if mob.has_active_path() {
        match mob.step_active_path(ctx.dt, ctx.world, 0.45, 1.3) {
            PathStepResult::Following => return BtStatus::Running,
            PathStepResult::Arrived => {
                mob.ai_state_is_moving = false;
                return BtStatus::Running;
            }
            PathStepResult::Blocked => {
                mob.shelter_search_timer = 0.0;
            }
        }
    }

    let dx = interior.x - mob.pos.x;
    let dz = interior.z - mob.pos.z;
    mob.target_yaw = dx.atan2(dz);
    mob.head_yaw_offset = 0.0;
    mob.ai_state_is_moving = dx * dx + dz * dz > 0.30 * 0.30;
    BtStatus::Running
}

fn bt_villager_player_interact<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let Some(target) = ctx.player_pos else {
        return BtStatus::Failure;
    };
    let dx = target.x - mob.pos.x;
    let dz = target.z - mob.pos.z;
    let dy = (target.y - mob.pos.y).abs();
    let dist_sq = dx * dx + dz * dz;

    if let Some(held) = ctx.player_held {
        if mob.kind.is_tempting_item(held) && dist_sq < 10.0 * 10.0 && dy < 6.0 {
            mob.active_goal = MobGoal::FacePlayer;
            mob.clear_path();
            mob.target_yaw = dx.atan2(dz);
            mob.head_yaw_offset = 0.0;
            mob.ai_state_is_moving = dist_sq > 2.2 * 2.2;
            return BtStatus::Running;
        }
    }

    if dist_sq < 3.5 * 3.5 && dy < 2.5 {
        mob.active_goal = MobGoal::FacePlayer;
        mob.clear_path();
        mob.target_yaw = dx.atan2(dz);
        mob.head_yaw_offset = 0.0;
        mob.ai_state_is_moving = false;
        return BtStatus::Running;
    }

    if matches!(mob.active_goal, MobGoal::FacePlayer) {
        mob.active_goal = MobGoal::Idle;
    }
    BtStatus::Failure
}

fn bt_villager_conversation<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    _ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let Some(partner_id) = mob.talk_partner_id else {
        if matches!(mob.active_goal, MobGoal::SocialChat { .. }) {
            mob.active_goal = MobGoal::Idle;
        }
        return BtStatus::Failure;
    };
    if mob.talk_timer <= 0.0 {
        mob.active_goal = MobGoal::Idle;
        return BtStatus::Failure;
    }
    mob.active_goal = MobGoal::SocialChat { partner_id };
    mob.clear_path();
    BtStatus::Running
}

fn bt_villager_return_home<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    let Some(home) = mob.home_pos else {
        return BtStatus::Failure;
    };
    let dx = home.x - mob.pos.x;
    let dz = home.z - mob.pos.z;
    let dist_sq = dx * dx + dz * dz;
    let returning = matches!(mob.active_goal, MobGoal::ReturnHome);
    if !returning && dist_sq <= 18.0 * 18.0 {
        return BtStatus::Failure;
    }
    if returning && dist_sq <= 10.0 * 10.0 {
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
        if mob.step_active_path(ctx.dt, ctx.world, 1.5, 1.2) == PathStepResult::Following {
            return BtStatus::Running;
        }
    }
    mob.target_yaw = dx.atan2(dz);
    mob.head_yaw_offset = 0.0;
    mob.ai_state_is_moving = true;
    BtStatus::Running
}

fn bt_villager_daytime_routine<W: MobWorldView + ?Sized>(
    mob: &mut Mob,
    ctx: &mut BtContext<'_, W>,
) -> BtStatus {
    // Follow an already planned routine path (workstation or gathering square).
    if matches!(
        mob.active_goal,
        MobGoal::WorkRoutine { working: false, .. } | MobGoal::GatherSquare { mingling: false, .. }
    ) {
        if mob.has_active_path() {
            match mob.step_active_path(ctx.dt, ctx.world, 0.75, 1.3) {
                PathStepResult::Following => return BtStatus::Running,
                PathStepResult::Arrived => {
                    mob.routine_target = None;
                    mob.routine_door = None;
                    mob.ai_state_is_moving = false;
                    mob.routine_timer = 5.5 + next_rng_f32(ctx.rng) * 5.5;
                    mob.ai_timer = 1.2;
                    mob.head_yaw_offset = (next_rng_f32(ctx.rng) - 0.5) * 0.45;
                    mob.active_goal = match mob.active_goal {
                        MobGoal::WorkRoutine { target, .. } => MobGoal::WorkRoutine {
                            target,
                            working: true,
                        },
                        MobGoal::GatherSquare { target, .. } => MobGoal::GatherSquare {
                            target,
                            mingling: true,
                        },
                        other => other,
                    };
                    return BtStatus::Running;
                }
                PathStepResult::Blocked => {
                    mob.active_goal = MobGoal::Idle;
                    mob.routine_target = None;
                    mob.routine_door = None;
                    mob.routine_timer = 0.7;
                    mob.ai_state_is_moving = false;
                    return BtStatus::Running;
                }
            }
        }
    }

    // Pause calmly while working at a workstation or mingling on the village square.
    if matches!(
        mob.active_goal,
        MobGoal::WorkRoutine { working: true, .. } | MobGoal::GatherSquare { mingling: true, .. }
    ) {
        mob.routine_timer = (mob.routine_timer - ctx.dt).max(0.0);
        if mob.routine_timer > 0.0 {
            mob.ai_state_is_moving = false;
            mob.ai_timer -= ctx.dt;
            if mob.ai_timer <= 0.0 {
                mob.head_yaw_offset = (next_rng_f32(ctx.rng) - 0.5) * 0.7;
                mob.ai_timer = 1.5 + next_rng_f32(ctx.rng) * 1.5;
            }
            return BtStatus::Running;
        }
        mob.active_goal = MobGoal::Idle;
    }

    // Wait out initial spawn routine cooldown (preserves pre-configured walks in tests).
    if mob.routine_timer > 0.0 {
        mob.routine_timer = (mob.routine_timer - ctx.dt).max(0.0);
        if mob.routine_timer > 0.0 {
            return BtStatus::Failure;
        }
    }

    // Support direct external `routine_target` (e.g. from unit tests) or pick a new schedule goal.
    let agent = PathAgent::for_mob(mob);
    if let Some(explicit) = mob.routine_target {
        if let Some(path) = find_voxel_path(ctx.world, mob.pos, explicit, agent, false) {
            mob.routine_door = first_door_on_path(ctx.world, &path);
            mob.active_goal = MobGoal::WorkRoutine {
                target: explicit,
                working: false,
            };
            mob.set_path(path);
            let _ = mob.step_active_path(ctx.dt, ctx.world, 0.75, 1.3);
            return BtStatus::Running;
        }
        mob.routine_target = None;
    }

    let anchor = mob.home_pos.unwrap_or(mob.pos);
    let afternoon = ctx.world.day_fraction() >= AFTERNOON_GATHER_FRACTION;
    let candidates = if afternoon {
        gather_outdoor_candidates(mob, ctx.world, anchor, 1.5, 6.5, agent, ctx.rng)
    } else {
        let mut work = find_workstation_candidates(mob, ctx.world, anchor, agent, ctx.rng);
        if work.is_empty() {
            work = gather_outdoor_candidates(mob, ctx.world, anchor, 2.5, 9.5, agent, ctx.rng);
        }
        work
    };

    for (_, spot) in candidates.into_iter().take(4) {
        if let Some(path) = find_voxel_path(ctx.world, mob.pos, spot, agent, false) {
            mob.routine_target = Some(spot);
            mob.routine_door = first_door_on_path(ctx.world, &path);
            mob.active_goal = if afternoon {
                MobGoal::GatherSquare {
                    target: spot,
                    mingling: false,
                }
            } else {
                MobGoal::WorkRoutine {
                    target: spot,
                    working: false,
                }
            };
            mob.set_path(path);
            let _ = mob.step_active_path(ctx.dt, ctx.world, 0.75, 1.3);
            return BtStatus::Running;
        }
    }

    // Fallback when waking up indoors with no workstation in range: exit through house door.
    if mob.is_indoors(ctx.world) {
        if let Some((door, out_pos)) = mob.find_exit_door_for_indoors(ctx.world) {
            if let Some(path) = find_voxel_path(ctx.world, mob.pos, out_pos, agent, true) {
                mob.routine_target = Some(out_pos);
                mob.routine_door = Some(door);
                mob.active_goal = MobGoal::GatherSquare {
                    target: out_pos,
                    mingling: false,
                };
                mob.set_path(path);
                let _ = mob.step_active_path(ctx.dt, ctx.world, 0.75, 1.3);
                return BtStatus::Running;
            }
        }
    }

    mob.routine_timer = 2.0;
    mob.ai_state_is_moving = false;
    BtStatus::Running
}

fn first_door_on_path<W: MobWorldView + ?Sized>(world: &W, path: &[Vec3]) -> Option<IVec3> {
    for &wp in path {
        let pos = IVec3::new(wp.x.floor() as i32, wp.y.round() as i32, wp.z.floor() as i32);
        if is_door_block(world.get_block(pos)) {
            return Some(pos);
        }
    }
    None
}

#[inline]
fn workstation_priority(profession: VillagerProfession, blk: BlockId) -> f32 {
    match profession {
        VillagerProfession::Farmer => match blk {
            BlockId::WheatCrop | BlockId::CarrotCrop | BlockId::PotatoCrop => 4.0,
            BlockId::FarmlandWet | BlockId::Farmland => 3.0,
            _ => 0.0,
        },
        VillagerProfession::Librarian => match blk {
            BlockId::Bookshelf => 4.0,
            BlockId::CraftingTable => 2.2,
            _ => 0.0,
        },
        VillagerProfession::Blacksmith => match blk {
            BlockId::Furnace | BlockId::FurnaceLit => 4.0,
            BlockId::StoneSlab => 2.0,
            _ => 0.0,
        },
        VillagerProfession::Cleric => match blk {
            BlockId::Glowstone => 3.5,
            BlockId::Bookshelf | BlockId::Chest => 2.5,
            _ => 0.0,
        },
        VillagerProfession::Butcher => match blk {
            BlockId::Furnace | BlockId::FurnaceLit => 3.5,
            BlockId::Chest | BlockId::CraftingTable => 2.5,
            _ => 0.0,
        },
        VillagerProfession::Nitwit => 0.0,
    }
}

fn find_workstation_candidates<W: MobWorldView + ?Sized>(
    mob: &Mob,
    world: &W,
    anchor: Vec3,
    agent: PathAgent,
    rng: &mut u32,
) -> Vec<(f32, Vec3)> {
    let prof = VillagerProfession::from_u8(mob.villager_profession);
    if prof == VillagerProfession::Nitwit {
        return Vec::new();
    }
    let ax = anchor.x.floor() as i32;
    let ay = anchor.y.floor() as i32;
    let az = anchor.z.floor() as i32;
    let mut results: Vec<(f32, Vec3)> = Vec::new();

    for dx in -14..=14 {
        for dz in -14..=14 {
            let dist_sq = (dx * dx + dz * dz) as f32;
            if dist_sq > 14.0 * 14.0 {
                continue;
            }
            let cx = ax + dx;
            let cz = az + dz;
            for dy in -2..=2 {
                let cy = ay + dy;
                if cy < 1 || cy > CHUNK_SIZE_Y - 3 {
                    continue;
                }
                let blk = world.get_block(IVec3::new(cx, cy, cz));
                let priority = workstation_priority(prof, blk);
                if priority <= 0.0 {
                    continue;
                }
                let spot = if matches!(blk, BlockId::Farmland | BlockId::FarmlandWet)
                    && node_stand_cost(world, IVec3::new(cx, cy + 1, cz), agent).is_some()
                {
                    Some(Vec3::new(cx as f32 + 0.5, (cy + 1) as f32, cz as f32 + 0.5))
                } else if matches!(
                    blk,
                    BlockId::WheatCrop | BlockId::CarrotCrop | BlockId::PotatoCrop
                ) && node_stand_cost(world, IVec3::new(cx, cy, cz), agent).is_some()
                {
                    Some(Vec3::new(cx as f32 + 0.5, cy as f32, cz as f32 + 0.5))
                } else {
                    [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().find_map(|(nx, nz)| {
                        let v = IVec3::new(cx + nx, cy, cz + nz);
                        node_stand_cost(world, v, agent)
                            .map(|_| Vec3::new(v.x as f32 + 0.5, cy as f32, v.z as f32 + 0.5))
                    })
                };
                if let Some(spot) = spot {
                    let score = priority * 10.0 - dist_sq.sqrt() * 0.45 + next_rng_f32(rng) * 1.5;
                    results.push((score, spot));
                }
            }
        }
    }
    results.sort_by(|a, b| b.0.total_cmp(&a.0));
    results
}

fn gather_outdoor_candidates<W: MobWorldView + ?Sized>(
    mob: &Mob,
    world: &W,
    anchor: Vec3,
    min_r: f32,
    max_r: f32,
    agent: PathAgent,
    rng: &mut u32,
) -> Vec<(f32, Vec3)> {
    let base_y = (mob.pos.y.floor() as i32).clamp(1, CHUNK_SIZE_Y - 3);
    let mut results: Vec<(f32, Vec3)> = Vec::new();
    for attempt in 0..16 {
        let angle = (attempt as f32) * 0.42 + next_rng_f32(rng) * 0.5;
        let ring = ((attempt % 4) as f32 + next_rng_f32(rng)) * 0.25;
        let radius = min_r + ring * (max_r - min_r);
        let cx = (anchor.x + angle.cos() * radius).floor() as i32;
        let cz = (anchor.z + angle.sin() * radius).floor() as i32;
        for dy in [0, 1, -1, 2, -2] {
            let cy = base_y + dy;
            let v = IVec3::new(cx, cy, cz);
            if node_stand_cost(world, v, agent).is_some() && !is_tile_indoors(world, cx, cy, cz) {
                let floor = world.get_block(IVec3::new(cx, cy - 1, cz));
                let bonus = match floor {
                    BlockId::Cobblestone | BlockId::Gravel | BlockId::Sand | BlockId::Sandstone => {
                        1.2
                    }
                    BlockId::Grass | BlockId::Planks => 0.5,
                    _ => 0.0,
                };
                let score = bonus - (dy.abs() as f32) * 0.3 + next_rng_f32(rng) * 0.4;
                results.push((score, Vec3::new(cx as f32 + 0.5, cy as f32, cz as f32 + 0.5)));
                break;
            }
        }
    }
    results.sort_by(|a, b| b.0.total_cmp(&a.0));
    results
}
