//! Lightweight, zero-allocation priority Behavior Tree primitives for intelligent village NPCs.
//! Gives each `Mob` a single explicit `MobGoal` driven by ordered `Selector` branches.

use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;

use super::MobWorldView;

/// Standard Behavior Tree tick result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BtStatus {
    Running,
    Success,
    Failure,
}

impl BtStatus {
    #[inline]
    pub(super) fn is_handled(self) -> bool {
        !matches!(self, BtStatus::Failure)
    }
}

/// Single authoritative active goal for Behavior-Tree-controlled mobs (`Villager`, `IronGolem`, `FallenGuardian`).
/// Eliminates conflicting boolean flags across shelter, patrol, routine, and conversation modules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MobGoal {
    Idle,
    EscapeWater { target: Vec3 },
    CombatChase { target: Vec3 },
    ReturnHome,
    GuardPause { remaining: f32 },
    Patrol { target: Vec3 },
    Shelter { door: Option<IVec3>, interior: Vec3 },
    ShelteredIndoors,
    FacePlayer,
    SocialChat { partner_id: u32 },
    WorkRoutine { target: Vec3, working: bool },
    GatherSquare { target: Vec3, mingling: bool },
}

/// Per-tick blackboard passed through Behavior Tree nodes.
pub(super) struct BtContext<'a, W: MobWorldView + ?Sized> {
    pub dt: f32,
    pub world: &'a W,
    pub rng: &'a mut u32,
    pub player_pos: Option<Vec3>,
    pub player_held: Option<BlockId>,
}

/// Runs a priority `Selector` over ordered behavior branches, returning on the first branch
/// that succeeds or is actively running (`BtStatus::Success | BtStatus::Running`).
#[inline]
pub(super) fn bt_selector<M, W: MobWorldView + ?Sized>(
    mob: &mut M,
    ctx: &mut BtContext<'_, W>,
    branches: &[for<'a, 'b, 'c> fn(&'a mut M, &'b mut BtContext<'c, W>) -> BtStatus],
) -> BtStatus {
    for branch in branches {
        let status = branch(mob, ctx);
        if status.is_handled() {
            return status;
        }
    }
    BtStatus::Failure
}
