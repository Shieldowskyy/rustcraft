//! Villager daily schedule: profession workstations, afternoon square gathering, and door transit.

use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;
use crate::features::player::trading::VillagerProfession;
use crate::features::world::CHUNK_SIZE_Y;

use super::ai::next_rng_f32;
use super::ai_villager::{doorway_transit_waypoint, is_tile_indoors};
use super::kind::MobKind;
use super::state::{column_drops_into_water, is_adjacent_to_water_pit, Mob};
use super::MobWorldView;

const ROUTINE_STUCK_PROGRESS_SQ: f32 = 0.35 * 0.35;
const ROUTINE_STUCK_TIMEOUT_SECS: f32 = 1.4;
const AFTERNOON_GATHER_FRACTION: f32 = 0.58;

#[inline]
fn is_safe_villager_tile<W: MobWorldView + ?Sized>(
    world: &W,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    if y < 1 || y > CHUNK_SIZE_Y - 3 {
        return false;
    }
    let floor = world.get_block(IVec3::new(x, y - 1, z));
    if !floor.is_solid() || matches!(floor, BlockId::Lava | BlockId::Cactus | BlockId::Water) {
        return false;
    }
    let feet = world.get_block(IVec3::new(x, y, z));
    let head = world.get_block(IVec3::new(x, y + 1, z));
    if feet.is_solid()
        || head.is_solid()
        || matches!(
            feet,
            BlockId::Water | BlockId::Lava | BlockId::Cactus | BlockId::Door | BlockId::DoorOpen
        )
        || matches!(head, BlockId::Water | BlockId::Lava | BlockId::Door | BlockId::DoorOpen)
    {
        return false;
    }
    !column_drops_into_water(world, x, y - 1, z) && !is_adjacent_to_water_pit(world, x, y, z)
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

fn find_profession_workstation<W: MobWorldView + ?Sized>(
    mob: &Mob,
    world: &W,
    anchor: Vec3,
    rng: &mut u32,
) -> Option<Vec3> {
    let prof = VillagerProfession::from_u8(mob.villager_profession);
    if prof == VillagerProfession::Nitwit {
        return None;
    }
    let ax = anchor.x.floor() as i32;
    let ay = anchor.y.floor() as i32;
    let az = anchor.z.floor() as i32;
    let mut best: Option<(f32, Vec3)> = None;

    // Scan in 1-block steps within 14 blocks of village home for a matching workstation block.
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
                // Stand directly on crops/farmland top, or adjacent to solid workstations (furnace/bookshelf).
                let stand_spot = if matches!(
                    blk,
                    BlockId::Farmland | BlockId::FarmlandWet
                ) && is_safe_villager_tile(world, cx, cy + 1, cz)
                {
                    Some(Vec3::new(cx as f32 + 0.5, (cy + 1) as f32, cz as f32 + 0.5))
                } else if matches!(
                    blk,
                    BlockId::WheatCrop | BlockId::CarrotCrop | BlockId::PotatoCrop
                ) && is_safe_villager_tile(world, cx, cy, cz)
                {
                    Some(Vec3::new(cx as f32 + 0.5, cy as f32, cz as f32 + 0.5))
                } else {
                    [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().find_map(|(nx, nz)| {
                        let (sx, sz) = (cx + nx, cz + nz);
                        is_safe_villager_tile(world, sx, cy, sz)
                            .then_some(Vec3::new(sx as f32 + 0.5, cy as f32, sz as f32 + 0.5))
                    })
                };
                if let Some(spot) = stand_spot {
                    let score = priority * 10.0 - dist_sq.sqrt() * 0.45 + next_rng_f32(rng) * 1.5;
                    if best.is_none_or(|(best_score, _)| score > best_score) {
                        best = Some((score, spot));
                    }
                }
            }
        }
    }
    best.map(|(_, pos)| pos)
}

fn find_outdoor_gathering_spot<W: MobWorldView + ?Sized>(
    mob: &Mob,
    world: &W,
    anchor: Vec3,
    min_r: f32,
    max_r: f32,
    rng: &mut u32,
) -> Option<Vec3> {
    let base_y = (mob.pos.y.floor() as i32).clamp(1, CHUNK_SIZE_Y - 3);
    let mut best: Option<(f32, Vec3)> = None;

    for attempt in 0..16 {
        let angle = (attempt as f32) * 0.42 + next_rng_f32(rng) * 0.5;
        let ring = ((attempt % 4) as f32 + next_rng_f32(rng)) * 0.25;
        let radius = min_r + ring * (max_r - min_r);
        let cx = (anchor.x + angle.cos() * radius).floor() as i32;
        let cz = (anchor.z + angle.sin() * radius).floor() as i32;
        for dy in [0, 1, -1, 2, -2] {
            let cy = base_y + dy;
            if is_safe_villager_tile(world, cx, cy, cz) && !is_tile_indoors(world, cx, cy, cz) {
                let floor = world.get_block(IVec3::new(cx, cy - 1, cz));
                let path_bonus = match floor {
                    BlockId::Cobblestone | BlockId::Gravel | BlockId::Sand | BlockId::Sandstone => {
                        1.2
                    }
                    BlockId::Grass | BlockId::Planks => 0.5,
                    _ => 0.0,
                };
                let score = path_bonus - (dy.abs() as f32) * 0.3 + next_rng_f32(rng) * 0.4;
                if best.is_none_or(|(s, _)| score > s) {
                    best = Some((score, Vec3::new(cx as f32 + 0.5, cy as f32, cz as f32 + 0.5)));
                }
                break;
            }
        }
    }
    best.map(|(_, pos)| pos)
}

impl Mob {
    /// Drives daytime villager routines: exiting houses after dawn, working near profession
    /// workstations in the morning/midday, and gathering on village paths in the afternoon.
    pub(super) fn update_villager_routine_ai<W: MobWorldView + ?Sized>(
        &mut self,
        dt: f32,
        world: &W,
        rng: &mut u32,
    ) -> bool {
        if self.kind != MobKind::Villager || !world.is_daytime() || world.is_thunderstorm() {
            return false;
        }

        // Let active door-approaching walks finish while initial routine timer is still counting down.
        if self.routine_target.is_none() && self.routine_door.is_none() {
            self.routine_timer = (self.routine_timer - dt).max(0.0);
            if self.routine_timer > 0.0 {
                // Idle pause at workstation/plaza: occasional gentle head look.
                if !self.ai_state_is_moving {
                    self.ai_timer -= dt;
                    if self.ai_timer <= 0.0 {
                        self.head_yaw_offset = (next_rng_f32(rng) - 0.5) * 0.7;
                        self.ai_timer = 1.4 + next_rng_f32(rng) * 1.6;
                    }
                    return true;
                }
                return false;
            }
        }

        // Pick a new daytime destination when none is active.
        if self.routine_target.is_none() {
            let anchor = self.home_pos.unwrap_or(self.pos);
            let afternoon = world.day_fraction() >= AFTERNOON_GATHER_FRACTION;
            let next_target = if afternoon {
                find_outdoor_gathering_spot(self, world, anchor, 1.5, 6.5, rng)
            } else {
                find_profession_workstation(self, world, anchor, rng)
                    .or_else(|| find_outdoor_gathering_spot(self, world, anchor, 2.5, 9.5, rng))
            };

            if let Some(target) = next_target {
                let self_indoors = self.is_indoors(world);
                let target_indoors = is_tile_indoors(
                    world,
                    target.x.floor() as i32,
                    target.y.floor() as i32,
                    target.z.floor() as i32,
                );
                self.routine_target = Some(target);
                self.routine_door = if self_indoors && !target_indoors {
                    self.find_exit_door_for_indoors(world).map(|(door, _)| door)
                } else if !self_indoors && target_indoors {
                    self.find_nearest_house_shelter(world).and_then(|(door, _)| door)
                } else {
                    None
                };
                self.stuck_timer = 0.0;
                self.progress_anchor = self.pos;
            } else if self.is_indoors(world) {
                if let Some((door, out_pos)) = self.find_exit_door_for_indoors(world) {
                    self.routine_door = Some(door);
                    self.routine_target = Some(out_pos);
                    self.stuck_timer = 0.0;
                    self.progress_anchor = self.pos;
                } else {
                    self.routine_timer = 2.5;
                    return false;
                }
            } else {
                self.routine_timer = 2.0;
                return false;
            }
        }

        let Some(target) = self.routine_target else {
            return false;
        };

        // Once across the doorway onto the destination side, release the transit door.
        if let Some(door) = self.routine_door {
            let ddx = self.pos.x - (door.x as f32 + 0.5);
            let ddz = self.pos.z - (door.z as f32 + 0.5);
            let target_indoors = is_tile_indoors(
                world,
                target.x.floor() as i32,
                target.y.floor() as i32,
                target.z.floor() as i32,
            );
            if self.is_indoors(world) == target_indoors && ddx * ddx + ddz * ddz > 1.55 * 1.55 {
                self.routine_door = None;
            }
        }

        let waypoint = if let Some(door) = self.routine_door {
            doorway_transit_waypoint(self.pos, door, target, world)
        } else {
            target
        };

        let dx = target.x - self.pos.x;
        let dz = target.z - self.pos.z;
        if dx * dx + dz * dz <= 1.25 * 1.25 && self.routine_door.is_none() {
            // Arrived at workstation or gathering spot: pause to work/mingle.
            self.routine_target = None;
            self.stuck_timer = 0.0;
            self.progress_anchor = self.pos;
            self.ai_state_is_moving = false;
            self.routine_timer = 5.5 + next_rng_f32(rng) * 5.5;
            self.ai_timer = 1.2;
            self.head_yaw_offset = (next_rng_f32(rng) - 0.5) * 0.45;
            return true;
        }

        // Stuck detection so a villager never wedges indefinitely against an unexpected obstacle.
        let pdx = self.pos.x - self.progress_anchor.x;
        let pdz = self.pos.z - self.progress_anchor.z;
        if pdx * pdx + pdz * pdz >= ROUTINE_STUCK_PROGRESS_SQ {
            self.progress_anchor = self.pos;
            self.stuck_timer = 0.0;
        } else {
            self.stuck_timer += dt;
            if self.stuck_timer >= ROUTINE_STUCK_TIMEOUT_SECS {
                self.routine_target = None;
                self.routine_door = None;
                self.nav_steer_sign = -self.nav_steer_sign;
                self.stuck_timer = 0.0;
                self.progress_anchor = self.pos;
                self.routine_timer = 0.8;
                self.ai_state_is_moving = false;
                return true;
            }
        }

        let wdx = waypoint.x - self.pos.x;
        let wdz = waypoint.z - self.pos.z;
        self.target_yaw = wdx.atan2(wdz);
        self.head_yaw_offset = 0.0;
        self.ai_state_is_moving = wdx * wdx + wdz * wdz > 0.20 * 0.20;
        true
    }
}
