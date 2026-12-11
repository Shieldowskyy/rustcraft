//! Deliberate obstacle-aware village patrol AI for `IronGolem` and `FallenGuardian`.
//! Picks AABB-validated outdoor waypoints around `home_pos`, pauses to stand guard,
//! and recovers cleanly from blocked paths without spinning or endless jumping.

use std::f32::consts::PI;

use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;
use crate::features::world::CHUNK_SIZE_Y;

use super::ai::next_rng_f32;
use super::ai_villager::is_tile_indoors;
use super::kind::MobKind;
use super::state::{column_drops_into_water, is_adjacent_to_water_pit, Mob};
use super::MobWorldView;

const GOLEM_STUCK_PROGRESS_SQ: f32 = 0.45 * 0.45;
const GOLEM_STUCK_TIMEOUT_SECS: f32 = 0.95;

#[inline]
fn is_golem_walkable_spot<W: MobWorldView + ?Sized>(
    world: &W,
    cx: i32,
    feet_y: i32,
    cz: i32,
    half_width: f32,
    height: f32,
) -> Option<f32> {
    if feet_y < 1 || feet_y > CHUNK_SIZE_Y - 4 {
        return None;
    }
    let floor = world.get_block(IVec3::new(cx, feet_y - 1, cz));
    if !floor.is_solid() || matches!(floor, BlockId::Lava | BlockId::Cactus | BlockId::Water) {
        return None;
    }
    for dy in 0..=2 {
        let blk = world.get_block(IVec3::new(cx, feet_y + dy, cz));
        if blk.is_solid()
            || matches!(
                blk,
                BlockId::Water | BlockId::Lava | BlockId::Cactus | BlockId::Door | BlockId::DoorOpen
            )
        {
            return None;
        }
    }
    if column_drops_into_water(world, cx, feet_y - 1, cz)
        || is_adjacent_to_water_pit(world, cx, feet_y, cz)
    {
        return None;
    }
    if is_tile_indoors(world, cx, feet_y, cz) {
        return None;
    }

    let x = cx as f32 + 0.5;
    let y = feet_y as f32;
    let z = cz as f32 + 0.5;
    let min = Vec3::new(x - half_width, y + 0.05, z - half_width);
    let max = Vec3::new(x + half_width, y + height, z + half_width);
    if world.box_collides(min, max) {
        return None;
    }

    let path_bonus = match floor {
        BlockId::Cobblestone | BlockId::Gravel | BlockId::Sand | BlockId::Sandstone => 1.0,
        BlockId::Grass | BlockId::Dirt | BlockId::Planks => 0.4,
        _ => 0.0,
    };
    Some(path_bonus)
}

fn find_walkable_golem_waypoint<W: MobWorldView + ?Sized>(
    mob: &Mob,
    world: &W,
    home: Vec3,
    rng: &mut u32,
) -> Option<Vec3> {
    let (min_r, max_r) = if mob.kind == MobKind::FallenGuardian {
        (3.5_f32, 9.0_f32)
    } else {
        (3.5_f32, 11.5_f32)
    };
    let hw = mob.kind.half_width();
    let h = mob.kind.height();
    let base_y = (mob.pos.y.floor() as i32).clamp(1, CHUNK_SIZE_Y - 4);

    let mut best: Option<(f32, Vec3)> = None;
    for attempt in 0..16 {
        let angle = mob.patrol_angle + (attempt as f32) * 0.42 + (next_rng_f32(rng) - 0.5) * 0.25;
        let ring = ((attempt % 4) as f32 + next_rng_f32(rng)) * 0.25;
        let radius = min_r + ring * (max_r - min_r);
        let cx = (home.x + angle.cos() * radius).floor() as i32;
        let cz = (home.z + angle.sin() * radius).floor() as i32;
        let dx_self = (cx as f32 + 0.5) - mob.pos.x;
        let dz_self = (cz as f32 + 0.5) - mob.pos.z;
        if dx_self * dx_self + dz_self * dz_self < 3.0 * 3.0 {
            continue;
        }

        for dy in [0, 1, -1, 2, -2, 3, -3] {
            let fy = base_y + dy;
            if let Some(path_bonus) = is_golem_walkable_spot(world, cx, fy, cz, hw, h) {
                let candidate = Vec3::new(cx as f32 + 0.5, fy as f32, cz as f32 + 0.5);
                // Prefer tiles reachable without huge height jumps and along village streets.
                let score = path_bonus - (dy.abs() as f32) * 0.25 + next_rng_f32(rng) * 0.35;
                if best.is_none_or(|(best_score, _)| score > best_score) {
                    best = Some((score, candidate));
                }
                break;
            }
        }
    }

    best.map(|(_, wp)| wp)
}

impl Mob {
    /// Drives calm village sentinel patrol for `IronGolem` and `FallenGuardian`.
    /// Returns `true` when patrol handled movement/pause for this tick.
    pub(super) fn update_golem_patrol_ai<W: MobWorldView + ?Sized>(
        &mut self,
        dt: f32,
        world: &W,
        rng: &mut u32,
    ) -> bool {
        let Some(home) = self.home_pos else {
            return false;
        };

        let leash_sq = if self.kind == MobKind::FallenGuardian {
            22.0 * 22.0
        } else {
            24.0 * 24.0
        };
        let home_dx = home.x - self.pos.x;
        let home_dz = home.z - self.pos.z;
        if home_dx * home_dx + home_dz * home_dz > leash_sq {
            self.patrol_target = None;
            self.patrol_pause_timer = 0.0;
            self.target_yaw = home_dx.atan2(home_dz);
            self.ai_state_is_moving = true;
            self.head_yaw_offset = 0.0;
            self.track_golem_stuck(dt);
            if self.stuck_timer >= GOLEM_STUCK_TIMEOUT_SECS {
                self.nav_steer_sign = -self.nav_steer_sign;
                self.stuck_timer = 0.0;
                self.progress_anchor = self.pos;
            }
            return true;
        }

        if self.patrol_pause_timer > 0.0 {
            self.patrol_pause_timer = (self.patrol_pause_timer - dt).max(0.0);
            self.ai_state_is_moving = false;
            self.ai_timer -= dt;
            if self.ai_timer <= 0.0 {
                self.head_yaw_offset = (next_rng_f32(rng) - 0.5) * 0.9;
                self.ai_timer = 1.3 + next_rng_f32(rng) * 1.2;
            }
            return true;
        }

        if let Some(target) = self.patrol_target {
            self.track_golem_stuck(dt);
            self.ai_timer -= dt;

            let dx = target.x - self.pos.x;
            let dz = target.z - self.pos.z;
            let dist_sq = dx * dx + dz * dz;
            if dist_sq < 1.8 * 1.8 {
                // Reached waypoint: stand guard calmly and scan the surroundings.
                self.patrol_target = None;
                self.stuck_timer = 0.0;
                self.progress_anchor = self.pos;
                self.ai_state_is_moving = false;
                self.patrol_pause_timer = 2.5 + next_rng_f32(rng) * 2.5;
                self.ai_timer = 1.0;
                self.head_yaw_offset = (next_rng_f32(rng) - 0.5) * 0.6;
                return true;
            }

            if self.stuck_timer >= GOLEM_STUCK_TIMEOUT_SECS || self.ai_timer <= 0.0 {
                // DLACZEGO: Porzucenie nieosiągalnego punktu i zmiana strony omijania (`nav_steer_sign`)
                // natychmiast przerywa utykanie na murkach, studniach i rogach domków.
                self.patrol_target = None;
                self.nav_steer_sign = -self.nav_steer_sign;
                self.stuck_timer = 0.0;
                self.progress_anchor = self.pos;
                self.patrol_angle = (self.patrol_angle + 1.15) % (PI * 2.0);
            } else {
                self.target_yaw = dx.atan2(dz);
                self.ai_state_is_moving = true;
                self.head_yaw_offset = 0.0;
                return true;
            }
        }

        self.patrol_angle = (self.patrol_angle + 0.78) % (PI * 2.0);
        if let Some(wp) = find_walkable_golem_waypoint(self, world, home, rng) {
            let dx = wp.x - self.pos.x;
            let dz = wp.z - self.pos.z;
            self.patrol_target = Some(wp);
            self.target_yaw = dx.atan2(dz);
            self.ai_state_is_moving = true;
            self.ai_timer = 8.0 + next_rng_f32(rng) * 4.0;
            self.stuck_timer = 0.0;
            self.progress_anchor = self.pos;
            self.head_yaw_offset = 0.0;
        } else {
            // Completely enclosed: hold position calmly instead of spinning or bashing into walls.
            self.ai_state_is_moving = false;
            self.patrol_pause_timer = 1.5;
            self.ai_timer = 1.0;
        }
        true
    }

    fn track_golem_stuck(&mut self, dt: f32) {
        let pdx = self.pos.x - self.progress_anchor.x;
        let pdz = self.pos.z - self.progress_anchor.z;
        if pdx * pdx + pdz * pdz >= GOLEM_STUCK_PROGRESS_SQ {
            self.progress_anchor = self.pos;
            self.stuck_timer = 0.0;
        } else {
            self.stuck_timer += dt;
        }
    }
}
