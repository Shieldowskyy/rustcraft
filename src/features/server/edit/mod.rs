//! Szybki silnik WorldEdit dla `ServerCore`: różdżka `//wand`, operacje sekcyjne `//set`, `//replace`, `//walls`,
//! `//sphere`, `//cyl`, schowek `RCSCHEM1` (`//copy`, `//paste`, `//rotate`, `//schem`) oraz `//undo` / `//redo`.

mod commands;
mod history;
mod section_ops;
mod wand;
#[cfg(test)]
mod tests;

pub use commands::{cmd_worldedit, WORLDEDIT_SUBCOMMANDS};
pub use wand::{is_player_holding_wand, try_handle_wand_selection, WORLDEDIT_WAND_TAG};
pub use history::{CompressedChunkSnapshot, EditHistoryEntry, EditState, PlayerClipboard};
pub use section_ops::{
    edit_cylinder, edit_replace, edit_set, edit_sphere, edit_undo_or_redo, edit_walls,
    parse_block_name, EditResult, MAX_EDIT_VOLUME,
};
