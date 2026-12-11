//! Villager night/thunderstorm indoor sheltering AI and wooden door open/close interaction.
//! Mutates `Mob` shelter/door state and queues `BlockId::Door`/`DoorOpen` transitions.

use std::collections::{HashMap, HashSet};

use crate::audio::SoundId;
use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::{door_aabb, BlockId, DOOR_THICKNESS};
use crate::features::world::CHUNK_SIZE_Y;

use super::kind::MobKind;
use super::state::{column_drops_into_water, is_adjacent_to_water_pit, Mob};
use super::MobWorldView;

#[inline]
fn is_solid_roof_block(blk: BlockId) -> bool {
    blk.is_solid() && !blk.is_leaves()
}

#[inline]
pub(super) fn is_door_block(blk: BlockId) -> bool {
    matches!(blk, BlockId::Door | BlockId::DoorOpen)
}

/// Computes the horizontal center of the open corridor inside a `Door`/`DoorOpen` block,
/// offset away from the `DOOR_THICKNESS` (`0.1875`) open leaf so a `Villager` (`half_width = 0.32`)
/// clears both the open door leaf and the opposite doorframe with ~0.086 blocks to spare.
pub(super) fn door_open_lane_center<W: MobWorldView + ?Sized>(door: IVec3, world: &W) -> Vec3 {
    let (min, max) = door_aabb(door.x, door.y, door.z, true, |x, y, z| {
        world.get_block(IVec3::new(x, y, z))
    });
    let x0 = door.x as f32;
    let z0 = door.z as f32;
    let leaf_thin_x = (max.x - min.x) < 0.5;
    let (cx, cz) = if leaf_thin_x {
        // Leaf rests along X=0 or X=1 while villager walks along Z.
        let lane_x = if (min.x - x0).abs() < 0.25 {
            x0 + DOOR_THICKNESS + (1.0 - DOOR_THICKNESS) * 0.5
        } else {
            x0 + (1.0 - DOOR_THICKNESS) * 0.5
        };
        (lane_x, z0 + 0.5)
    } else {
        // Leaf rests along Z=0 or Z=1 while villager walks along X.
        let lane_z = if (min.z - z0).abs() < 0.25 {
            z0 + DOOR_THICKNESS + (1.0 - DOOR_THICKNESS) * 0.5
        } else {
            z0 + (1.0 - DOOR_THICKNESS) * 0.5
        };
        (x0 + 0.5, lane_z)
    };
    Vec3::new(cx, door.y as f32, cz)
}

/// Computes a smooth 2-stage transit waypoint through `door` toward `destination`, aligning the
/// villager laterally to the open-lane center before stepping across the threshold.
pub(super) fn doorway_transit_waypoint<W: MobWorldView + ?Sized>(
    pos: Vec3,
    door: IVec3,
    destination: Vec3,
    world: &W,
) -> Vec3 {
    let (min, max) = door_aabb(door.x, door.y, door.z, true, |x, y, z| {
        world.get_block(IVec3::new(x, y, z))
    });
    let lane = door_open_lane_center(door, world);
    let walk_along_z = (max.x - min.x) < 0.5;

    if walk_along_z {
        let dir = if destination.z >= lane.z { 1.0_f32 } else { -1.0_f32 };
        let signed_progress = (pos.z - lane.z) * dir;
        if signed_progress >= 0.65 {
            destination
        } else if (pos.x - lane.x).abs() > 0.18 && signed_progress < -0.35 {
            Vec3::new(lane.x, lane.y, lane.z - dir * 0.70)
        } else {
            Vec3::new(lane.x, lane.y, lane.z + dir * 0.95)
        }
    } else {
        let dir = if destination.x >= lane.x { 1.0_f32 } else { -1.0_f32 };
        let signed_progress = (pos.x - lane.x) * dir;
        if signed_progress >= 0.65 {
            destination
        } else if (pos.z - lane.z).abs() > 0.18 && signed_progress < -0.35 {
            Vec3::new(lane.x - dir * 0.70, lane.y, lane.z)
        } else {
            Vec3::new(lane.x + dir * 0.95, lane.y, lane.z)
        }
    }
}

/// Returns true if `(ix, feet_y, iz)` is under a solid non-leaf roof (2..=6 blocks above)
/// and enclosed by at least two walls/doors within 5 blocks horizontally.
pub(super) fn is_tile_indoors<W: MobWorldView + ?Sized>(
    world: &W,
    ix: i32,
    feet_y: i32,
    iz: i32,
) -> bool {
    let has_roof = (2..=6).any(|dy| is_solid_roof_block(world.get_block(IVec3::new(ix, feet_y + dy, iz))));
    if !has_roof {
        return false;
    }

    let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let mut walls = 0u8;
    for (dx, dz) in dirs {
        for step in 1..=5 {
            let b = world.get_block(IVec3::new(ix + dx * step, feet_y + 1, iz + dz * step));
            if b.is_solid() || is_door_block(b) {
                walls += 1;
                break;
            }
        }
    }
    walls >= 2
}

#[inline]
fn is_standable_interior<W: MobWorldView + ?Sized>(
    world: &W,
    ix: i32,
    feet_y: i32,
    iz: i32,
) -> bool {
    if feet_y < 1 || feet_y > CHUNK_SIZE_Y - 3 {
        return false;
    }
    let floor = world.get_block(IVec3::new(ix, feet_y - 1, iz));
    if !floor.is_solid() || matches!(floor, BlockId::Lava | BlockId::Cactus) {
        return false;
    }
    let feet = world.get_block(IVec3::new(ix, feet_y, iz));
    let head = world.get_block(IVec3::new(ix, feet_y + 1, iz));
    !feet.is_solid()
        && !head.is_solid()
        && !matches!(feet, BlockId::Lava | BlockId::Water | BlockId::Door | BlockId::DoorOpen)
        && !matches!(head, BlockId::Lava | BlockId::Water | BlockId::Door | BlockId::DoorOpen)
        && is_tile_indoors(world, ix, feet_y, iz)
}

impl Mob {
    #[inline]
    pub(super) fn is_indoors<W: MobWorldView + ?Sized>(&self, world: &W) -> bool {
        let ix = self.pos.x.floor() as i32;
        let iy = self.pos.y.floor() as i32;
        let iz = self.pos.z.floor() as i32;
        is_tile_indoors(world, ix, iy, iz)
    }

    /// Searches nearby village/player houses (up to 18 blocks horizontally, ±2 vertically) for a
    /// doorway leading into a roofed interior. Returns `(Some(door_bottom), interior_pos)`.
    pub(super) fn find_nearest_house_shelter<W: MobWorldView + ?Sized>(
        &self,
        world: &W,
    ) -> Option<(Option<IVec3>, Vec3)> {
        let ox = self.pos.x.floor() as i32;
        let oy = self.pos.y.floor() as i32;
        let oz = self.pos.z.floor() as i32;

        let mut best_door: Option<(f32, IVec3, Vec3)> = None;
        const DOOR_RADIUS: i32 = 18;

        for dx in -DOOR_RADIUS..=DOOR_RADIUS {
            for dz in -DOOR_RADIUS..=DOOR_RADIUS {
                let horiz_sq = (dx * dx + dz * dz) as f32;
                if horiz_sq > (DOOR_RADIUS * DOOR_RADIUS) as f32 {
                    continue;
                }
                if let Some((best_score, _, _)) = best_door {
                    if horiz_sq >= best_score {
                        continue;
                    }
                }
                let cx = ox + dx;
                let cz = oz + dz;
                for dy in -2..=2 {
                    let cy = oy + dy;
                    if cy < 1 || cy > CHUNK_SIZE_Y - 3 {
                        continue;
                    }
                    let blk = world.get_block(IVec3::new(cx, cy, cz));
                    if !is_door_block(blk) {
                        continue;
                    }
                    // Only consider the bottom block of a 2-block-tall door.
                    let below = world.get_block(IVec3::new(cx, cy - 1, cz));
                    if is_door_block(below) {
                        continue;
                    }

                    // Find the interior side of this door (prefer 2 blocks inside so the villager clears the door).
                    let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)];
                    for (nx, nz) in dirs {
                        let (ix1, iz1) = (cx + nx, cz + nz);
                        if !is_standable_interior(world, ix1, cy, iz1) {
                            continue;
                        }
                        let (ix2, iz2) = (cx + nx * 2, cz + nz * 2);
                        let (tx, tz) = if is_standable_interior(world, ix2, cy, iz2) {
                            (ix2, iz2)
                        } else {
                            (ix1, iz1)
                        };
                        let score = horiz_sq + (dy.abs() as f32) * 3.0;
                        if best_door.is_none_or(|(s, _, _)| score < s) {
                            best_door = Some((
                                score,
                                IVec3::new(cx, cy, cz),
                                Vec3::new(tx as f32 + 0.5, cy as f32, tz as f32 + 0.5),
                            ));
                        }
                    }
                    break;
                }
            }
        }

        if let Some((_, door, interior)) = best_door {
            return Some((Some(door), interior));
        }

        // Fallback: any nearby enclosed roofed interior within 12 blocks (e.g. open doorway or blacksmith).
        let mut best_open: Option<(f32, Vec3)> = None;
        for dx in -12..=12 {
            for dz in -12..=12 {
                let horiz_sq = (dx * dx + dz * dz) as f32;
                if horiz_sq > 144.0 {
                    continue;
                }
                if let Some((best_score, _)) = best_open {
                    if horiz_sq >= best_score {
                        continue;
                    }
                }
                let cx = ox + dx;
                let cz = oz + dz;
                for dy in -2..=2 {
                    let cy = oy + dy;
                    if is_standable_interior(world, cx, cy, cz) {
                        let score = horiz_sq + (dy.abs() as f32) * 3.0;
                        if best_open.is_none_or(|(s, _)| score < s) {
                            best_open =
                                Some((score, Vec3::new(cx as f32 + 0.5, cy as f32, cz as f32 + 0.5)));
                        }
                        break;
                    }
                }
            }
        }
        best_open.map(|(_, pos)| (None, pos))
    }

    /// Finds the nearest exit door leading outdoors from an indoor tile (for morning routine exit).
    pub(super) fn find_exit_door_for_indoors<W: MobWorldView + ?Sized>(
        &self,
        world: &W,
    ) -> Option<(IVec3, Vec3)> {
        let ox = self.pos.x.floor() as i32;
        let oy = self.pos.y.floor() as i32;
        let oz = self.pos.z.floor() as i32;
        let mut best: Option<(f32, IVec3, Vec3)> = None;

        for dx in -8..=8 {
            for dz in -8..=8 {
                let horiz_sq = (dx * dx + dz * dz) as f32;
                if horiz_sq > 64.0 {
                    continue;
                }
                if let Some((best_score, _, _)) = best {
                    if horiz_sq >= best_score {
                        continue;
                    }
                }
                let cx = ox + dx;
                let cz = oz + dz;
                for dy in -1..=1 {
                    let cy = oy + dy;
                    if cy < 1 || cy > CHUNK_SIZE_Y - 3 {
                        continue;
                    }
                    let blk = world.get_block(IVec3::new(cx, cy, cz));
                    if !is_door_block(blk)
                        || is_door_block(world.get_block(IVec3::new(cx, cy - 1, cz)))
                    {
                        continue;
                    }
                    for (nx, nz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        let (tx, tz) = (cx + nx * 2, cz + nz * 2);
                        let (ox1, oz1) = (cx + nx, cz + nz);
                        let outside_ok = |x: i32, z: i32| -> bool {
                            let floor = world.get_block(IVec3::new(x, cy - 1, z));
                            let feet = world.get_block(IVec3::new(x, cy, z));
                            let head = world.get_block(IVec3::new(x, cy + 1, z));
                            floor.is_solid()
                                && !matches!(floor, BlockId::Lava | BlockId::Cactus | BlockId::Water)
                                && !feet.is_solid()
                                && !head.is_solid()
                                && !matches!(feet, BlockId::Water | BlockId::Lava)
                                && !column_drops_into_water(world, x, cy - 1, z)
                                && !is_adjacent_to_water_pit(world, x, cy, z)
                                && !is_tile_indoors(world, x, cy, z)
                        };
                        if !outside_ok(ox1, oz1) {
                            continue;
                        }
                        let (ex, ez) = if outside_ok(tx, tz) {
                            (tx, tz)
                        } else {
                            (ox1, oz1)
                        };
                        let score = horiz_sq + (dy.abs() as f32) * 3.0;
                        if best.is_none_or(|(s, _, _)| score < s) {
                            best = Some((
                                score,
                                IVec3::new(cx, cy, cz),
                                Vec3::new(ex as f32 + 0.5, cy as f32, ez as f32 + 0.5),
                            ));
                        }
                    }
                    break;
                }
            }
        }
        best.map(|(_, door, out_pos)| (door, out_pos))
    }

    /// Steers a `Villager` indoors at night or during a thunderstorm and keeps them safely inside.
    pub(super) fn update_villager_shelter_ai<W: MobWorldView + ?Sized>(
        &mut self,
        dt: f32,
        world: &W,
    ) -> bool {
        if self.kind != MobKind::Villager {
            return false;
        }
        let needs_shelter = !world.is_daytime() || world.is_thunderstorm();
        if !needs_shelter {
            if self.shelter_target.is_some() {
                // Wake up immediately at sunrise so villagers exit houses for their daytime routine.
                self.routine_timer = 0.0;
            }
            self.shelter_target = None;
            self.shelter_door = None;
            return false;
        }

        // Shelter overrides daytime routines and social chats.
        self.routine_target = None;
        self.routine_door = None;
        self.talk_partner_id = None;
        self.talk_timer = 0.0;

        // Once safely indoors and clear of the doorway, stay inside until morning/clear weather.
        let clear_of_door = self.shelter_door.is_none_or(|d| {
            let dx = self.pos.x - (d.x as f32 + 0.5);
            let dz = self.pos.z - (d.z as f32 + 0.5);
            dx * dx + dz * dz > 1.35 * 1.35
        });
        if self.is_indoors(world) && clear_of_door {
            self.ai_state_is_moving = false;
            return true;
        }

        self.shelter_search_timer = (self.shelter_search_timer - dt).max(0.0);
        if self.shelter_target.is_none() || self.shelter_search_timer <= 0.0 {
            if let Some((door, interior)) = self.find_nearest_house_shelter(world) {
                self.shelter_door = door;
                self.shelter_target = Some(interior);
            } else {
                self.shelter_door = None;
                self.shelter_target = None;
            }
            self.shelter_search_timer = 1.0;
        }

        let Some(interior) = self.shelter_target else {
            return false;
        };

        // Two-stage navigation through the exact open-lane center of the doorway.
        let waypoint = if let Some(door) = self.shelter_door {
            doorway_transit_waypoint(self.pos, door, interior, world)
        } else {
            interior
        };

        let dx = waypoint.x - self.pos.x;
        let dz = waypoint.z - self.pos.z;
        self.target_yaw = dx.atan2(dz);
        self.head_yaw_offset = 0.0;
        self.ai_state_is_moving = dx * dx + dz * dz > 0.25 * 0.25;
        true
    }
}

/// Finds the bottom block and current block ID of a 2-block-tall wooden door ahead of a villager.
fn find_door_ahead<W: MobWorldView + ?Sized>(mob: &Mob, world: &W) -> Option<(IVec3, BlockId)> {
    // Prioritize an explicitly targeted shelter/routine door when within arm's reach so
    // brief steering deflection near a closed door never prevents opening it.
    for targeted in [mob.shelter_door, mob.routine_door].into_iter().flatten() {
        let dx = (targeted.x as f32 + 0.5) - mob.pos.x;
        let dz = (targeted.z as f32 + 0.5) - mob.pos.z;
        let dy = (targeted.y as f32 - mob.pos.y).abs();
        if dx * dx + dz * dz <= 1.55 * 1.55 && dy <= 1.2 {
            let blk = world.get_block(targeted);
            if is_door_block(blk) {
                return Some((targeted, blk));
            }
        }
    }

    let feet_y = mob.pos.y.floor() as i32;
    let probe_yaws = [mob.target_yaw, mob.yaw];
    let probe_dists = [0.35f32, 0.70f32, 1.05f32, 1.35f32];

    for yaw in probe_yaws {
        let dir_x = yaw.sin();
        let dir_z = yaw.cos();
        for dist in probe_dists {
            let px = (mob.pos.x + dir_x * dist).floor() as i32;
            let pz = (mob.pos.z + dir_z * dist).floor() as i32;
            for dy in [0, 1] {
                let pos = IVec3::new(px, feet_y + dy, pz);
                let blk = world.get_block(pos);
                if is_door_block(blk) {
                    let below = IVec3::new(px, feet_y + dy - 1, pz);
                    let below_blk = world.get_block(below);
                    return Some(if is_door_block(below_blk) {
                        (below, below_blk)
                    } else {
                        (pos, blk)
                    });
                }
            }
        }
    }
    None
}

/// Handles villagers opening closed wooden doors in their path and closing them behind themselves.
/// Uses per-door cooldowns and per-tick deduplication so crowds never spam open/close sounds or block doorways.
pub(super) fn try_villager_door_interaction<W: MobWorldView + ?Sized>(
    mob_index: usize,
    mob: &mut Mob,
    dt: f32,
    world: &W,
    villagers: &[(usize, Vec3)],
    pending_block_changes: &mut Vec<(IVec3, BlockId)>,
    door_cooldowns: &mut HashMap<IVec3, f32>,
    tick_toggled_doors: &mut HashSet<IVec3>,
) {
    if mob.kind != MobKind::Villager || mob.is_dead {
        return;
    }

    // 1. Open any closed wooden door directly ahead while walking, or adopt an already-open doorway.
    if mob.ai_state_is_moving || mob.shelter_door.is_some() || mob.routine_door.is_some() {
        if let Some((door_bottom, door_blk)) = find_door_ahead(mob, world) {
            if door_blk == BlockId::DoorOpen {
                if mob.opened_door.is_none() {
                    mob.opened_door = Some(door_bottom);
                    mob.door_close_timer = 1.4;
                }
                return;
            }
            let on_cooldown = door_cooldowns
                .get(&door_bottom)
                .copied()
                .unwrap_or(0.0)
                > 0.0;
            if tick_toggled_doors.contains(&door_bottom) {
                // DLACZEGO: Inny wieśniak otworzył te same drzwi w tej samej klatce — śledź je bez duplikowania dźwięku.
                if mob.opened_door.is_none() {
                    mob.opened_door = Some(door_bottom);
                    mob.door_close_timer = 1.8;
                }
                return;
            }
            if !on_cooldown {
                let top = IVec3::new(door_bottom.x, door_bottom.y + 1, door_bottom.z);
                pending_block_changes.push((door_bottom, BlockId::DoorOpen));
                if world.get_block(top) == BlockId::Door {
                    pending_block_changes.push((top, BlockId::DoorOpen));
                }
                tick_toggled_doors.insert(door_bottom);
                door_cooldowns.insert(door_bottom, 0.75);
                mob.opened_door = Some(door_bottom);
                mob.door_close_timer = 1.8;
                mob.pending_sound = Some(SoundId::DoorOpen);
                return;
            }
        }
    }

    // 2. Close a previously opened door once the villager and any nearby crowd have fully cleared the doorway.
    if let Some(door_bottom) = mob.opened_door {
        mob.door_close_timer = (mob.door_close_timer - dt).max(0.0);
        if world.get_block(door_bottom) != BlockId::DoorOpen {
            mob.opened_door = None;
            return;
        }
        let dx = mob.pos.x - (door_bottom.x as f32 + 0.5);
        let dz = mob.pos.z - (door_bottom.z as f32 + 0.5);
        let dist_sq = dx * dx + dz * dz;

        let cleared =
            dist_sq > 1.55 * 1.55 || (mob.door_close_timer <= 0.0 && dist_sq > 1.05 * 1.05);
        if cleared {
            // DLACZEGO: Promień 1.85 przekracza zasięg otwierania (1.15), zapobiegając walce dwóch wieśniaków o skrzydło drzwi.
            let another_in_doorway = villagers.iter().any(|&(idx, pos)| {
                if idx == mob_index {
                    return false;
                }
                let odx = pos.x - (door_bottom.x as f32 + 0.5);
                let odz = pos.z - (door_bottom.z as f32 + 0.5);
                odx * odx + odz * odz < 1.85 * 1.85
            });
            let on_cooldown = door_cooldowns
                .get(&door_bottom)
                .copied()
                .unwrap_or(0.0)
                > 0.0;
            if !another_in_doorway && !on_cooldown && !tick_toggled_doors.contains(&door_bottom) {
                let top = IVec3::new(door_bottom.x, door_bottom.y + 1, door_bottom.z);
                pending_block_changes.push((door_bottom, BlockId::Door));
                if world.get_block(top) == BlockId::DoorOpen {
                    pending_block_changes.push((top, BlockId::Door));
                }
                tick_toggled_doors.insert(door_bottom);
                door_cooldowns.insert(door_bottom, 0.75);
                mob.pending_sound = Some(SoundId::DoorClose);
                mob.opened_door = None;
            }
        }
    }
}
