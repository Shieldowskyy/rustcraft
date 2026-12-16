//! Szybki silnik WorldEdit dla `ServerCore`: różdżka `//wand`, pędzle `//brush` (`/br`) + `//mask`/`//gmask`,
//! wzorce `%`, operacje sekcyjne `//set`/`//replace`/`//walls`/`//sphere`/`//cyl`, schowek `RCSCHEM1` i `//undo`/`//redo`.

mod brush;
mod brush_modifiers;
mod brush_ops;
mod brush_smooth;
mod commands;
mod history;
mod pattern;
mod section_ops;
mod wand;
#[cfg(test)]
mod tests;

pub use brush::{
    is_player_holding_brush, BRUSH_SUBCOMMANDS, MAX_BRUSH_RANGE, WORLDEDIT_BRUSH_TAG_PREFIX,
};
pub use brush_modifiers::try_handle_brush_use;
pub use brush_ops::{BrushBinding, BrushShape};
pub use commands::{cmd_worldedit, WORLDEDIT_SUBCOMMANDS};
pub use history::{CompressedChunkSnapshot, EditHistoryEntry, EditState, PlayerClipboard};
pub use pattern::{is_voxel_block, parse_block_name, BlockMask, BlockPattern};
pub use section_ops::{
    edit_cylinder, edit_replace, edit_replace_masked, edit_set, edit_set_pattern, edit_sphere,
    edit_undo_or_redo, edit_walls, edit_walls_pattern, EditResult, MAX_EDIT_VOLUME,
};
pub use wand::{is_player_holding_wand, try_handle_wand_selection, WORLDEDIT_WAND_TAG};
