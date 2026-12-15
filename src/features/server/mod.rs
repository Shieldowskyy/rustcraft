//! Autorytatywny silnik gry `ServerCore` współdzielony między trybem lokalnym a serwerem dedykowanym.
//! Nie zawiera zależności TCP ani platformowego kodu `#[cfg]`.

pub mod api;
pub mod audit;
mod bans;
mod block_change;
#[cfg(test)]
mod block_change_tests;
mod block_drops;
mod chunk_stream;
mod command_help;
mod command_parse;
mod commands;
mod commands_admin;
mod commands_effects;
mod commands_locate;
mod commands_mod;
mod commands_region;
mod commands_tpa;
mod core;
pub mod edit;
mod entities;
mod entities_audio;
mod entities_arrows;
mod entities_tick;
#[cfg(test)]
mod entity_tests;
mod inventory_actions;
mod inventory_auth;
mod inventory_containers;
#[cfg(test)]
mod inventory_tests;
mod inventory_use;
mod local_session;
mod local_session_save;
#[cfg(test)]
mod local_session_tests;
mod movement_auth;
#[cfg(test)]
mod movement_auth_tests;
#[cfg(test)]
mod p3_tests;
#[cfg(test)]
mod p4_tests;
pub mod op_auth;
mod packet_dispatch;
mod permissions;
mod persistence;
mod persistence_containers;
mod persistence_regions;
mod player_state;
#[cfg(test)]
mod player_state_tests;
mod portal_build;
#[cfg(test)]
mod portal_tests;
mod portals;
mod quest_actions;
#[cfg(test)]
mod quest_actions_tests;
mod replication;
mod sim_blocks;
#[cfg(test)]
mod sim_blocks_tests;
mod sim_fluids;
mod sim_leaves;
mod sim_interact;
mod sim_pressure_plates;
mod simulation;
mod skins;
mod slot_store;
#[cfg(test)]
mod slot_store_tests;
mod world_store;
mod world_trim;
#[cfg(test)]
mod world_trim_tests;
mod world_workers;
mod worldmap_stream;
mod worlds;

pub use api::{
    ActivePlayerModal, BlockBreakEvent, BlockInteractEvent, BlockPlaceEvent, CustomScriptEvent,
    EntityDamageEvent, EntityDeathEvent, EntityInteractEvent, EntitySpawnEvent, EventBus,
    EventCallback, EventKind, EventPriority, ItemMetaStore, ItemUseEvent, ListenerHandle,
    OpenModalKind, OwnerId, PlayerChatEvent, PlayerCommandEvent, PlayerDamageEvent,
    PlayerDeathEvent, PlayerJoinEvent, PlayerMoveBlockEvent, PlayerQuitEvent, PlayerRegionEvent,
    PlayerRespawnEvent, Region, RegionFlags, RegionManager, RegionShape, ScriptCommandContext,
    ScriptCommandDef, ScriptCommandHandler, ScriptCommandRegistry, ScriptModalActionEvent,
    ServerApiState, ServerEvent, ServerTickEvent, TeamDef, TeamManager, UiStateManager,
    MAX_SCRIPT_DEPTH,
};
pub use audit::{AuditCause, AuditFilter, AuditLog, AuditRecord, RollbackAction, RollbackSummary};
pub use bans::{ensure_default_player_list_files, BanStore};
pub use block_change::{
    ActorId, BlockActor, BlockChange, BlockChangeBus, BlockChangeOutcome, BulkBlockChange,
    ChangeCause,
};
pub use command_help::{
    all_command_names_for_completion, format_command_help, format_help_summary,
};
pub use command_parse::{parse_mob_kind, parse_time_value};
pub use commands_region::PlayerSelection;
pub use core::{AnticheatConfig, ServerCore, ServerCoreConfig, ServerOutgoing, ServerPlayer};
pub use edit::{EditResult, EditState};
pub use local_session::{LocalServerSession, LocalSessionEvent};
pub use permissions::{gamemode_name, parse_gamemode, OpsStore, PermissionLevel};
pub use persistence::{LevelMeta, WorldPersistence};
pub use persistence_regions::{
    dim_dir_name, migrate_legacy_chunks_to_regions, region_dir_path, region_file_path, MigrateStats,
};
pub use portals::{portal_link_from_entry, portal_link_to_entry};
pub use replication::{PlayerDirty, Replicated, ReplicationHub, WorldDirty};
pub use slot_store::{
    convert_world_to_slot_dir, load_or_convert_slot_world,
    load_or_convert_slot_world_with_progress, save_local_session_slot,
};
pub use world_store::{ServerChunk, ServerWorld};
pub use world_trim::{
    parse_duration_ticks, parse_trim_args, trim_world_chunks, TrimOptions, TrimReport,
};
pub use worlds::{
    DynamicWorld, SavedRegionSnapshot, WorldRegistry, WorldRuleValue, WorldRules,
    WORLD_ID_OVERWORLD, WORLD_ID_RETHER,
};
