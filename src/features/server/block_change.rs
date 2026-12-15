//! Jednolity kanał zmian bloków (`BlockChangeBus`) dla `ServerCore`.
//! Każda mutacja bloku przechodzi przez bramkę veto (`RegionManager`), replikację i emisję typowanego `BlockChange`
//! dla audytu (CoreProtect), statystyk chunków (`ChunkMeta`) oraz historii cofania (WorldEdit).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::core::coords::WorldPos;
use crate::core::math::IVec3;
use crate::features::blocks::BlockId;
use crate::features::world::{DimensionId, CHUNK_SIZE_Y};

use super::api::OwnerId;
use super::core::ServerCore;

const RECENT_RING_CAPACITY: usize = 4096;

/// Skompaktowany, internowany identyfikator sprawcy w `BlockChangeBus` (zero alokacji na gorącej ścieżce).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ActorId(pub u32);

impl ActorId {
    pub const ENVIRONMENT: Self = Self(0);
    pub const CONSOLE: Self = Self(1);
    pub const MOB: Self = Self(2);
}

/// Sprawca zmiany bloku w czasie wykonania (`Copy`, bez alokacji na stosie/stercie).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockActor {
    Environment,
    Console,
    Mob,
    Player(u32),
    Script(OwnerId),
}

/// Przyczyna zmiany bloku na serwerze.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeCause {
    Break,
    Place,
    Interact,
    Cascade,
    Explosion,
    Fluid,
    Gravity,
    Growth,
    Decay,
    Ruststone,
    Portal,
    Script,
    Edit(u64),
    Rollback(u64),
}

impl ChangeCause {
    /// Zwraca `true`, gdy zmiana reprezentuje celową ingerencję w teren (istotną dla `/world trim --no-edits`).
    #[inline]
    pub const fn is_player_edit(self) -> bool {
        matches!(
            self,
            Self::Break | Self::Place | Self::Portal | Self::Edit(_)
        )
    }

    /// Zwraca `true` dla wysokoczęstotliwościowych przełączeń sygnałowych (np. miganie przewodów/lamp Ruststone).
    #[inline]
    pub const fn is_transient_signal(self) -> bool {
        matches!(self, Self::Ruststone)
    }
}

/// Pojedyncza zautoryzowana zmiana bloku wraz ze stanem sprzed i po mutacji.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockChange {
    pub world_id: u16,
    pub dim: DimensionId,
    pub pos: WorldPos,
    pub old_block: BlockId,
    pub old_meta: u8,
    pub new_block: BlockId,
    pub new_meta: u8,
    pub actor: BlockActor,
    pub actor_id: ActorId,
    pub cause: ChangeCause,
    pub tick: u64,
}

/// Zbiorcze zdarzenie masowej operacji na blokach (WorldEdit, duży schemat, `fill`/`replace`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BulkBlockChange {
    pub op_id: u64,
    pub world_id: u16,
    pub dim: DimensionId,
    pub min: WorldPos,
    pub max: WorldPos,
    pub block_count: u64,
    pub actor: BlockActor,
    pub actor_id: ActorId,
    pub cause: ChangeCause,
    pub tick: u64,
}

/// Rezultat próby nałożenia zmiany bloku przez `ServerCore::apply_block_change`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockChangeOutcome {
    Applied(BlockChange),
    Unchanged,
    Vetoed,
    Unloaded,
}

impl BlockChangeOutcome {
    #[inline]
    pub const fn is_applied(self) -> bool {
        matches!(self, Self::Applied(_))
    }
}

type ChangeListener = Box<dyn FnMut(&BlockChange, &str) + Send>;
type BulkListener = Box<dyn FnMut(&BulkBlockChange, &str) + Send>;

/// Szyna zmian bloków przechowująca tablicę internowanych aktorów, pierścień ostatnich zmian i subskrybentów.
pub struct BlockChangeBus {
    actors: Vec<Arc<str>>,
    actor_by_name: HashMap<Arc<str>, ActorId>,
    script_names: HashMap<OwnerId, ActorId>,
    recent: VecDeque<BlockChange>,
    listeners: Vec<ChangeListener>,
    bulk_listeners: Vec<BulkListener>,
    next_op_id: u64,
    pub total_emitted: u64,
    pub total_vetoed: u64,
    pub total_bulk_ops: u64,
}

impl Default for BlockChangeBus {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockChangeBus {
    pub fn new() -> Self {
        let mut bus = Self {
            actors: Vec::with_capacity(32),
            actor_by_name: HashMap::with_capacity(32),
            script_names: HashMap::new(),
            recent: VecDeque::with_capacity(256),
            listeners: Vec::new(),
            bulk_listeners: Vec::new(),
            next_op_id: 1,
            total_emitted: 0,
            total_vetoed: 0,
            total_bulk_ops: 0,
        };
        debug_assert_eq!(bus.intern_actor("#environment"), ActorId::ENVIRONMENT);
        debug_assert_eq!(bus.intern_actor("#console"), ActorId::CONSOLE);
        debug_assert_eq!(bus.intern_actor("#mob"), ActorId::MOB);
        bus
    }

    pub fn intern_actor(&mut self, name: &str) -> ActorId {
        if let Some(&id) = self.actor_by_name.get(name) {
            return id;
        }
        let arc: Arc<str> = Arc::from(name);
        let id = ActorId(self.actors.len() as u32);
        self.actors.push(Arc::clone(&arc));
        self.actor_by_name.insert(arc, id);
        id
    }

    pub fn register_script_owner(&mut self, owner: OwnerId, plugin_id: &str) -> ActorId {
        let label = format!("#script:{plugin_id}");
        let id = self.intern_actor(&label);
        self.script_names.insert(owner, id);
        id
    }

    pub fn resolve_script_owner(&mut self, owner: OwnerId) -> ActorId {
        if let Some(&id) = self.script_names.get(&owner) {
            return id;
        }
        let label = format!("#script:{}", owner.0);
        let id = self.intern_actor(&label);
        self.script_names.insert(owner, id);
        id
    }

    pub fn actor_name(&self, id: ActorId) -> &str {
        self.actors
            .get(id.0 as usize)
            .map_or("#unknown", |s| s.as_ref())
    }

    pub fn alloc_op_id(&mut self) -> u64 {
        let id = self.next_op_id;
        self.next_op_id = self.next_op_id.wrapping_add(1).max(1);
        id
    }

    pub fn subscribe<F>(&mut self, listener: F)
    where
        F: FnMut(&BlockChange, &str) + Send + 'static,
    {
        self.listeners.push(Box::new(listener));
    }

    pub fn subscribe_bulk<F>(&mut self, listener: F)
    where
        F: FnMut(&BulkBlockChange, &str) + Send + 'static,
    {
        self.bulk_listeners.push(Box::new(listener));
    }

    pub fn recent_changes(&self) -> &VecDeque<BlockChange> {
        &self.recent
    }

    pub fn clear_recent(&mut self) {
        self.recent.clear();
    }

    pub(super) fn record_veto(&mut self) {
        self.total_vetoed = self.total_vetoed.saturating_add(1);
    }

    pub(super) fn emit(&mut self, change: BlockChange) {
        self.total_emitted = self.total_emitted.saturating_add(1);
        if self.recent.len() >= RECENT_RING_CAPACITY {
            self.recent.pop_front();
        }
        self.recent.push_back(change);
        let name = self
            .actors
            .get(change.actor_id.0 as usize)
            .cloned()
            .unwrap_or_else(|| Arc::from("#unknown"));
        for listener in &mut self.listeners {
            listener(&change, &name);
        }
    }

    pub(super) fn emit_bulk(&mut self, bulk: BulkBlockChange) {
        self.total_bulk_ops = self.total_bulk_ops.saturating_add(1);
        let name = self
            .actors
            .get(bulk.actor_id.0 as usize)
            .cloned()
            .unwrap_or_else(|| Arc::from("#unknown"));
        for listener in &mut self.bulk_listeners {
            listener(&bulk, &name);
        }
    }
}

impl ServerCore {
    /// Mapuje `BlockActor` czasu wykonania na trwały, internowany `ActorId` (np. nick gracza lub ID skryptu).
    pub fn resolve_block_actor(&mut self, actor: BlockActor) -> ActorId {
        match actor {
            BlockActor::Environment => ActorId::ENVIRONMENT,
            BlockActor::Console => ActorId::CONSOLE,
            BlockActor::Mob => ActorId::MOB,
            BlockActor::Player(pid) => {
                if let Some(p) = self.players.get(&pid) {
                    let nick = p.nickname.clone();
                    self.block_changes.intern_actor(&nick)
                } else {
                    self.block_changes.intern_actor("#player")
                }
            }
            BlockActor::Script(owner) => self.block_changes.resolve_script_owner(owner),
        }
    }

    /// Sprawdza, czy zmiana bloku jest dozwolona przez reguły regionów (`RegionManager`).
    /// Zwraca `true`, gdy zmiana jest DOZWOLONA; `false`, gdy region nakłada veto.
    pub fn check_block_change_veto(
        &self,
        world_id: u16,
        dim: DimensionId,
        pos: WorldPos,
        actor: BlockActor,
        cause: ChangeCause,
    ) -> bool {
        if world_id > 1 {
            return true;
        }
        if matches!(
            actor,
            BlockActor::Console | BlockActor::Script(_)
        ) || matches!(cause, ChangeCause::Rollback(_))
        {
            return true;
        }
        let flags = self.api.regions.effective_flags_at_block(dim, pos.as_ivec3());
        match cause {
            ChangeCause::Explosion if flags.tnt == Some(false) => return false,
            ChangeCause::Fluid if flags.fluid_flow == Some(false) => return false,
            _ => {}
        }
        if let BlockActor::Player(pid) = actor {
            if let Some(p) = self.players.get(&pid) {
                if self
                    .api
                    .regions
                    .is_member_or_owner_at_block(dim, pos.as_ivec3(), &p.nickname)
                {
                    return true;
                }
            }
            match cause {
                ChangeCause::Break if flags.break_blocks == Some(false) => return false,
                ChangeCause::Place if flags.build == Some(false) => return false,
                ChangeCause::Interact if flags.interact == Some(false) => return false,
                _ => {}
            }
        }
        true
    }

    /// Główny punkt wejścia dla każdej pojedynczej mutacji bloku w `ServerCore`.
    pub fn apply_block_change(
        &mut self,
        world_id: u16,
        pos: WorldPos,
        new_block: BlockId,
        new_meta: u8,
        actor: BlockActor,
        cause: ChangeCause,
    ) -> BlockChangeOutcome {
        let iv = pos.as_ivec3();
        if (iv.y as u32) >= CHUNK_SIZE_Y as u32 {
            return BlockChangeOutcome::Unloaded;
        }
        let (dim, old_block, old_meta) = {
            let Some((storage, env)) = self.world_storage(world_id) else {
                return BlockChangeOutcome::Unloaded;
            };
            let Some((ob, om)) = storage.peek_block_with_meta(env, iv) else {
                return BlockChangeOutcome::Unloaded;
            };
            (env, ob, om)
        };
        if old_block == new_block && old_meta == new_meta {
            return BlockChangeOutcome::Unchanged;
        }
        if !self.check_block_change_veto(world_id, dim, pos, actor, cause) {
            self.block_changes.record_veto();
            return BlockChangeOutcome::Vetoed;
        }
        let player_edit = matches!(actor, BlockActor::Player(_)) && cause.is_player_edit();
        let tick = self.api.tick_counter;
        let mutated = self
            .world_storage_mut(world_id)
            .and_then(|(storage, env)| {
                storage.set_block_with_meta_tracked(env, iv, new_block, new_meta, player_edit, tick)
            })
            .is_some();
        if !mutated {
            return BlockChangeOutcome::Unloaded;
        }

        if world_id <= 1 {
            self.mark_block_dirty(dim, iv, new_block, new_meta);
        } else {
            self.emit_block_change_to_world(world_id, dim, iv, new_block, new_meta);
        }

        let actor_id = self.resolve_block_actor(actor);
        let change = BlockChange {
            world_id,
            dim,
            pos,
            old_block,
            old_meta,
            new_block,
            new_meta,
            actor,
            actor_id,
            cause,
            tick,
        };
        let actor_label = self.block_changes.actor_name(actor_id).to_string();
        self.block_changes.emit(change);
        self.audit.record_block_change(
            &change,
            &actor_label,
            super::audit::current_unix_secs(),
        );
        BlockChangeOutcome::Applied(change)
    }

    /// Skrót dla głównych wymiarów (`Overworld`/`Rether`) ustawiający blok z `meta = 0`.
    #[inline]
    pub(super) fn apply_dim_block(
        &mut self,
        dim: DimensionId,
        pos: IVec3,
        new_block: BlockId,
        actor: BlockActor,
        cause: ChangeCause,
    ) -> bool {
        self.apply_block_change(
            u16::from(dim.to_u8()),
            WorldPos(pos),
            new_block,
            0,
            actor,
            cause,
        )
        .is_applied()
    }

    /// Skrót dla głównych wymiarów (`Overworld`/`Rether`) ustawiający blok wraz z metadanymi.
    #[inline]
    pub(super) fn apply_dim_block_meta(
        &mut self,
        dim: DimensionId,
        pos: IVec3,
        new_block: BlockId,
        new_meta: u8,
        actor: BlockActor,
        cause: ChangeCause,
    ) -> bool {
        self.apply_block_change(
            u16::from(dim.to_u8()),
            WorldPos(pos),
            new_block,
            new_meta,
            actor,
            cause,
        )
        .is_applied()
    }
}
