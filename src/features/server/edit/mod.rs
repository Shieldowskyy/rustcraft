//! Szybki silnik WorldEdit dla `ServerCore`: operacje sekcyjne `//set`, `//replace`, `//walls`, `//sphere`, `//cyl`,
//! schowek `RCSCHEM1` (`//copy`, `//paste`, `//rotate`, `//schem`) oraz skompresowane `//undo` / `//redo`.

mod commands;
mod history;
mod section_ops;
#[cfg(test)]
mod tests;

pub use commands::cmd_worldedit;
pub use history::{CompressedChunkSnapshot, EditHistoryEntry, EditState, PlayerClipboard};
pub use section_ops::{
    edit_cylinder, edit_replace, edit_set, edit_sphere, edit_undo_or_redo, edit_walls,
    parse_block_name, EditResult, MAX_EDIT_VOLUME,
};
