//! Bounded 3D voxel A* pathfinder and waypoint follower for terrestrial mobs.
//! Validates real AABB clearance, 1-block step-ups, safe drops, wooden doors (aligned to the
//! open door lane), and rejects village well rims and open water shafts.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;
use crate::features::world::CHUNK_SIZE_Y;

use super::ai_villager::{door_open_lane_center, is_door_block};
use super::kind::MobKind;
use super::state::{column_drops_into_water, is_adjacent_to_water_pit, Mob};
use super::MobWorldView;

const MAX_ASTAR_EXPANSIONS: usize = 220;
const CARDINAL_COST: u32 = 10;
const DIAGONAL_COST: u32 = 14;
const STEP_UP_EXTRA_COST: u32 = 4;
const DROP_EXTRA_COST: u32 = 3;
const DOOR_EXTRA_COST: u32 = 4;
const WATER_EDGE_EXTRA_COST: u32 = 16;

/// Physical footprint and traversal capabilities for an A* path query.
#[derive(Clone, Copy, Debug)]
pub(super) struct PathAgent {
    pub half_width: f32,
    pub height: f32,
    pub can_open_doors: bool,
    pub avoid_water: bool,
    pub max_drop: i32,
}

impl PathAgent {
    pub(super) fn for_mob(mob: &Mob) -> Self {
        let scale = if mob.is_baby { 0.5 } else { 1.0 };
        Self {
            half_width: mob.kind.half_width() * scale,
            height: mob.kind.height() * scale,
            can_open_doors: mob.kind == MobKind::Villager,
            avoid_water: !mob.in_water && !mob.kind.is_aquatic(),
            max_drop: 2,
        }
    }
}

#[inline]
fn heuristic(a: IVec3, b: IVec3) -> u32 {
    let dx = (a.x - b.x).unsigned_abs();
    let dz = (a.z - b.z).unsigned_abs();
    let dy = (a.y - b.y).unsigned_abs();
    let (lo, hi) = if dx < dz { (dx, dz) } else { (dz, dx) };
    lo * DIAGONAL_COST + (hi - lo) * CARDINAL_COST + dy * 12
}

#[inline]
fn is_hazard(b: BlockId, avoid_water: bool) -> bool {
    matches!(b, BlockId::Lava | BlockId::Cactus) || (avoid_water && b == BlockId::Water)
}

/// Checks whether `agent` can stand at voxel feet coordinate `pos`, returning extra traversal cost.
pub(super) fn node_stand_cost<W: MobWorldView + ?Sized>(
    world: &W,
    pos: IVec3,
    agent: PathAgent,
) -> Option<u32> {
    if pos.y < 1 || pos.y > CHUNK_SIZE_Y - 4 {
        return None;
    }
    let floor = world.get_block(IVec3::new(pos.x, pos.y - 1, pos.z));
    if !floor.is_solid() || is_hazard(floor, agent.avoid_water) {
        return None;
    }

    let feet = world.get_block(pos);
    let head = world.get_block(IVec3::new(pos.x, pos.y + 1, pos.z));
    let is_door_tile = is_door_block(feet);

    if is_door_tile {
        if !agent.can_open_doors {
            return None;
        }
        if head.is_solid() && !is_door_block(head) {
            return None;
        }
    } else {
        if feet.is_solid() || is_hazard(feet, agent.avoid_water) {
            return None;
        }
        if head.is_solid() || is_hazard(head, agent.avoid_water) {
            return None;
        }
        if agent.height > 2.0 {
            let top = world.get_block(IVec3::new(pos.x, pos.y + 2, pos.z));
            if top.is_solid() || is_hazard(top, agent.avoid_water) || is_door_block(top) {
                return None;
            }
        }
    }

    if agent.avoid_water && column_drops_into_water(world, pos.x, pos.y - 1, pos.z) {
        return None;
    }

    // Wide mobs (Iron Golem, half_width=0.65) check full AABB above 1-block step height so they
    // never squeeze into 1-block wall gaps while still walking cleanly up 1-block terrain slopes.
    if agent.half_width >= 0.45 && !is_door_tile {
        let cx = pos.x as f32 + 0.5;
        let cy = pos.y as f32;
        let cz = pos.z as f32 + 0.5;
        let hw = agent.half_width;
        let low_hw = 0.42_f32.min(hw);
        let lower_hit = world.box_collides(
            Vec3::new(cx - low_hw, cy + 0.05, cz - low_hw),
            Vec3::new(cx + low_hw, cy + 0.95, cz + low_hw),
        );
        let torso_hit = world.box_collides(
            Vec3::new(cx - hw, cy + 1.05, cz - hw),
            Vec3::new(cx + hw, cy + agent.height, cz + hw),
        );
        if lower_hit || torso_hit {
            return None;
        }
    }

    let mut extra = 0u32;
    if is_door_tile {
        extra += DOOR_EXTRA_COST;
    }
    if agent.avoid_water && is_adjacent_to_water_pit(world, pos.x, pos.y, pos.z) {
        extra += WATER_EDGE_EXTRA_COST;
    }
    Some(extra)
}

/// Checks if stepping from `from` to horizontal neighbor `(nx, nz)` is valid and returns `(dest, cost)`.
fn evaluate_cardinal_step<W: MobWorldView + ?Sized>(
    world: &W,
    from: IVec3,
    nx: i32,
    nz: i32,
    agent: PathAgent,
) -> Option<(IVec3, u32)> {
    // 1. Same elevation (dy = 0)
    let flat = IVec3::new(nx, from.y, nz);
    if let Some(extra) = node_stand_cost(world, flat, agent) {
        return Some((flat, CARDINAL_COST + extra));
    }

    // 2. One-block step-up (dy = +1): verify headroom at `from` and forbid climbing onto village well rims.
    let head_clear_y = from.y + if agent.height > 2.0 { 3 } else { 2 };
    if head_clear_y < CHUNK_SIZE_Y {
        let ceiling = world.get_block(IVec3::new(from.x, head_clear_y, from.z));
        if !ceiling.is_solid() {
            let up = IVec3::new(nx, from.y + 1, nz);
            // DLACZEGO: Odrzucenie 1-blokowego wejścia na krawędź przylegającą do szybu wody
            // całkowicie uniemożliwia wchodzenie na murek studni (`CenterWell`) i wpadanie do środka.
            let is_well_rim = agent.avoid_water && is_adjacent_to_water_pit(world, up.x, up.y, up.z);
            if !is_well_rim {
                if let Some(extra) = node_stand_cost(world, up, agent) {
                    return Some((up, CARDINAL_COST + STEP_UP_EXTRA_COST + extra));
                }
            }
        }
    }

    // 3. Safe step-down (dy = -1..-max_drop): verify open air at `from.y` above destination first.
    let entry_feet = world.get_block(flat);
    let entry_head = world.get_block(IVec3::new(nx, from.y + 1, nz));
    let can_enter_drop = !entry_feet.is_solid()
        && !entry_head.is_solid()
        && !is_hazard(entry_feet, agent.avoid_water)
        && !is_hazard(entry_head, agent.avoid_water);
    if can_enter_drop {
        for drop in 1..=agent.max_drop {
            let down = IVec3::new(nx, from.y - drop, nz);
            if let Some(extra) = node_stand_cost(world, down, agent) {
                return Some((down, CARDINAL_COST + DROP_EXTRA_COST * (drop as u32) + extra));
            }
            if world.get_block(down).is_solid() {
                break;
            }
        }
    }
    None
}

/// Computes a bounded 3D voxel A* path from `start_pos` to `goal_pos`.
/// When `allow_partial` is false, returns `None` if `goal_pos` cannot be reached within budget.
pub(super) fn find_voxel_path<W: MobWorldView + ?Sized>(
    world: &W,
    start_pos: Vec3,
    goal_pos: Vec3,
    agent: PathAgent,
    allow_partial: bool,
) -> Option<Vec<Vec3>> {
    let start = IVec3::new(
        start_pos.x.floor() as i32,
        start_pos.y.round() as i32,
        start_pos.z.floor() as i32,
    );
    let goal = IVec3::new(
        goal_pos.x.floor() as i32,
        goal_pos.y.round() as i32,
        goal_pos.z.floor() as i32,
    );

    if start == goal {
        return Some(vec![goal_pos]);
    }

    let mut open: BinaryHeap<Reverse<(u32, u32, [i32; 3])>> = BinaryHeap::new();
    let mut g_score: HashMap<IVec3, u32> = HashMap::new();
    let mut came_from: HashMap<IVec3, IVec3> = HashMap::new();

    g_score.insert(start, 0);
    open.push(Reverse((heuristic(start, goal), 0, [start.x, start.y, start.z])));

    let mut best_node = start;
    let mut best_h = heuristic(start, goal);
    let mut reached: Option<IVec3> = None;
    let mut expansions = 0usize;

    while let Some(Reverse((_, cur_g, arr))) = open.pop() {
        let cur = IVec3::new(arr[0], arr[1], arr[2]);
        if cur_g > *g_score.get(&cur).unwrap_or(&u32::MAX) {
            continue;
        }
        let h_cur = heuristic(cur, goal);
        if h_cur < best_h {
            best_h = h_cur;
            best_node = cur;
        }
        if (cur.x - goal.x).abs() <= 0 && (cur.z - goal.z).abs() <= 0 && (cur.y - goal.y).abs() <= 1
        {
            reached = Some(cur);
            break;
        }
        expansions += 1;
        if expansions >= MAX_ASTAR_EXPANSIONS {
            break;
        }

        // Cardinal neighbors
        let mut flat_open = [false; 4];
        let cardinals = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        for (idx, (dx, dz)) in cardinals.into_iter().enumerate() {
            if let Some((next, step_cost)) =
                evaluate_cardinal_step(world, cur, cur.x + dx, cur.z + dz, agent)
            {
                if next.y == cur.y && !is_door_block(world.get_block(next)) {
                    flat_open[idx] = true;
                }
                let ng = cur_g + step_cost;
                if ng < *g_score.get(&next).unwrap_or(&u32::MAX) {
                    g_score.insert(next, ng);
                    came_from.insert(next, cur);
                    let f = ng + heuristic(next, goal);
                    open.push(Reverse((f, ng, [next.x, next.y, next.z])));
                }
            }
        }

        // Flat diagonal neighbors (strictly forbid cutting corners around walls or doors)
        let cur_is_door = is_door_block(world.get_block(cur));
        if !cur_is_door {
            let diagonals = [
                (1, 1, 0, 2),
                (1, -1, 0, 3),
                (-1, 1, 1, 2),
                (-1, -1, 1, 3),
            ];
            for (dx, dz, c1, c2) in diagonals {
                if !(flat_open[c1] && flat_open[c2]) {
                    continue;
                }
                let next = IVec3::new(cur.x + dx, cur.y, cur.z + dz);
                if is_door_block(world.get_block(next)) {
                    continue;
                }
                if let Some(extra) = node_stand_cost(world, next, agent) {
                    let ng = cur_g + DIAGONAL_COST + extra;
                    if ng < *g_score.get(&next).unwrap_or(&u32::MAX) {
                        g_score.insert(next, ng);
                        came_from.insert(next, cur);
                        let f = ng + heuristic(next, goal);
                        open.push(Reverse((f, ng, [next.x, next.y, next.z])));
                    }
                }
            }
        }
    }

    let end_node = match reached {
        Some(node) => node,
        None if allow_partial && best_node != start => best_node,
        None => return None,
    };

    // Reconstruct voxel path from `start` (excluded) to `end_node` (included).
    let mut nodes = Vec::new();
    let mut cursor = end_node;
    while cursor != start {
        nodes.push(cursor);
        let Some(&prev) = came_from.get(&cursor) else {
            break;
        };
        cursor = prev;
    }
    nodes.reverse();
    if nodes.is_empty() {
        return None;
    }

    // Convert voxel centers to world-space waypoints, aligning doors and their immediate
    // approach/exit tiles to the exact open-lane center so villagers never snag on door leaves.
    let mut waypoints: Vec<Vec3> = nodes
        .iter()
        .map(|&n| {
            if is_door_block(world.get_block(n)) {
                door_open_lane_center(n, world)
            } else {
                Vec3::new(n.x as f32 + 0.5, n.y as f32, n.z as f32 + 0.5)
            }
        })
        .collect();

    for i in 0..nodes.len() {
        if !is_door_block(world.get_block(nodes[i])) {
            continue;
        }
        let lane = waypoints[i];
        if i > 0 {
            let prev = nodes[i - 1];
            if prev.x == nodes[i].x {
                waypoints[i - 1].x = lane.x;
            } else if prev.z == nodes[i].z {
                waypoints[i - 1].z = lane.z;
            }
        }
        if i + 1 < nodes.len() {
            let next = nodes[i + 1];
            if next.x == nodes[i].x {
                waypoints[i + 1].x = lane.x;
            } else if next.z == nodes[i].z {
                waypoints[i + 1].z = lane.z;
            }
        }
    }

    // If starting directly adjacent to a door (`nodes[0]` is the door), prepend an aligned
    // approach waypoint on `start` whenever laterally off-lane so the villager clears the leaf.
    if is_door_block(world.get_block(nodes[0])) {
        let lane = waypoints[0];
        let mut approach = Vec3::new(start.x as f32 + 0.5, start.y as f32, start.z as f32 + 0.5);
        let mut off_lane = false;
        if start.x == nodes[0].x && (start_pos.x - lane.x).abs() > 0.12 {
            approach.x = lane.x;
            off_lane = true;
        } else if start.z == nodes[0].z && (start_pos.z - lane.z).abs() > 0.12 {
            approach.z = lane.z;
            off_lane = true;
        }
        if off_lane {
            waypoints.insert(0, approach);
        }
    }

    Some(waypoints)
}

/// Finds the nearest dry standable shore block within `radius` when a land mob falls into water.
pub(super) fn find_nearest_dry_bank<W: MobWorldView + ?Sized>(
    world: &W,
    pos: Vec3,
    radius: i32,
) -> Option<Vec3> {
    let ox = pos.x.floor() as i32;
    let oy = pos.y.floor() as i32;
    let oz = pos.z.floor() as i32;
    let mut best: Option<(f32, Vec3)> = None;

    for dx in -radius..=radius {
        for dz in -radius..=radius {
            let d2 = (dx * dx + dz * dz) as f32;
            if d2 < 0.5 || d2 > (radius * radius) as f32 {
                continue;
            }
            for dy in [0, 1, 2, -1] {
                let cx = ox + dx;
                let cy = oy + dy;
                let cz = oz + dz;
                if cy < 1 || cy > CHUNK_SIZE_Y - 3 {
                    continue;
                }
                let floor = world.get_block(IVec3::new(cx, cy - 1, cz));
                let feet = world.get_block(IVec3::new(cx, cy, cz));
                let head = world.get_block(IVec3::new(cx, cy + 1, cz));
                if floor.is_solid()
                    && !matches!(floor, BlockId::Water | BlockId::Lava | BlockId::Cactus)
                    && !feet.is_solid()
                    && !head.is_solid()
                    && feet != BlockId::Water
                    && head != BlockId::Water
                {
                    let score = d2 + (dy.abs() as f32) * 2.0;
                    if best.is_none_or(|(s, _)| score < s) {
                        best = Some((score, Vec3::new(cx as f32 + 0.5, cy as f32, cz as f32 + 0.5)));
                    }
                    break;
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

impl Mob {
    #[inline]
    pub(super) fn clear_path(&mut self) {
        self.path.clear();
        self.path_index = 0;
        self.stuck_timer = 0.0;
        self.progress_anchor = self.pos;
    }

    #[inline]
    pub(super) fn has_active_path(&self) -> bool {
        self.path_index < self.path.len()
    }

    pub(super) fn set_path(&mut self, waypoints: Vec<Vec3>) {
        self.path = waypoints;
        self.path_index = 0;
        self.stuck_timer = 0.0;
        self.progress_anchor = self.pos;
    }

    /// Advances along the cached A* path, returning `true` while still en route,
    /// or `false` once the final waypoint is reached (or if the path became blocked/stuck).
    pub(super) fn step_active_path<W: MobWorldView + ?Sized>(
        &mut self,
        dt: f32,
        world: &W,
        arrival_radius: f32,
        stuck_timeout: f32,
    ) -> PathStepResult {
        while self.path_index < self.path.len() {
            let wp = self.path[self.path_index];
            let dx = wp.x - self.pos.x;
            let dz = wp.z - self.pos.z;
            let dy = (wp.y - self.pos.y).abs();
            let is_last = self.path_index + 1 == self.path.len();
            let reach = if is_last { arrival_radius } else { 0.42 };
            let max_dy = if is_last { 1.3 } else { 0.65 };
            if dx * dx + dz * dz <= reach * reach && dy <= max_dy {
                self.path_index += 1;
                self.stuck_timer = 0.0;
                self.progress_anchor = self.pos;
            } else {
                break;
            }
        }

        let Some(&wp) = self.path.get(self.path_index) else {
            self.clear_path();
            return PathStepResult::Arrived;
        };

        // Re-validate the immediate next voxel so freshly placed blocks/water invalidate cleanly.
        let wp_voxel = IVec3::new(
            wp.x.floor() as i32,
            wp.y.round() as i32,
            wp.z.floor() as i32,
        );
        if node_stand_cost(world, wp_voxel, PathAgent::for_mob(self)).is_none() {
            self.clear_path();
            return PathStepResult::Blocked;
        }

        let pdx = self.pos.x - self.progress_anchor.x;
        let pdz = self.pos.z - self.progress_anchor.z;
        if pdx * pdx + pdz * pdz >= 0.30 * 0.30 {
            self.progress_anchor = self.pos;
            self.stuck_timer = 0.0;
        } else {
            self.stuck_timer += dt;
            if self.stuck_timer >= stuck_timeout {
                self.clear_path();
                return PathStepResult::Blocked;
            }
        }

        let dx = wp.x - self.pos.x;
        let dz = wp.z - self.pos.z;
        self.target_yaw = dx.atan2(dz);
        self.head_yaw_offset = 0.0;
        self.ai_state_is_moving = true;
        PathStepResult::Following
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathStepResult {
    Following,
    Arrived,
    Blocked,
}
