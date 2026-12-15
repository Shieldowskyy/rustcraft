//! Container and inventory sorting (`SortMode`, `sort_slots`): merges compatible partial stacks
//! and orders items deterministically while strictly preserving item multiset conservation.

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::core::i18n::{current_language, Language};
use crate::features::blocks::BlockId;

use super::ItemStack;

/// Ordering strategy used by container sort buttons and middle-click sorting.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SortMode {
    #[default]
    Category,
    Name,
    Count,
}

impl SortMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Category => Self::Name,
            Self::Name => Self::Count,
            Self::Count => Self::Category,
        }
    }

    pub fn label(self) -> &'static str {
        match (current_language(), self) {
            (Language::Polish, Self::Category) => "Kategoria",
            (Language::Polish, Self::Name) => "Nazwa A-Z",
            (Language::Polish, Self::Count) => "Ilosc",
            (Language::English, Self::Category) => "Category",
            (Language::English, Self::Name) => "Name A-Z",
            (Language::English, Self::Count) => "Count",
        }
    }

    pub fn tooltip(self, is_gamepad: bool) -> String {
        match (current_language(), is_gamepad) {
            (Language::Polish, false) => {
                format!("Sortuj: {} (LPM: sortuj | PPM: tryb)", self.label())
            }
            (Language::Polish, true) => {
                format!("Sortuj: {} ([A]: sortuj | [X]: tryb)", self.label())
            }
            (Language::English, false) => {
                format!("Sort: {} (LMB: sort | RMB: mode)", self.label())
            }
            (Language::English, true) => {
                format!("Sort: {} ([A]: sort | [X]: mode)", self.label())
            }
        }
    }
}

/// Maps a block/item to a coarse gameplay category bucket for `SortMode::Category`.
pub fn item_sort_category(block: BlockId) -> u8 {
    if block.is_sword() || block.is_bow() || block.is_arrow() || block.is_shield() {
        return 0; // Weapons & Combat
    }
    if block.is_tool()
        || matches!(
            block,
            BlockId::Shears | BlockId::FlintAndSteel | BlockId::FishingRod
        )
    {
        return 1; // Tools
    }
    if block.is_armor() {
        return 2; // Armor
    }
    if block.is_food()
        || block.is_crop()
        || block.is_sapling()
        || matches!(
            block,
            BlockId::WheatSeeds | BlockId::Wheat | BlockId::BoneMeal | BlockId::Kelp | BlockId::Seagrass
        )
    {
        return 3; // Food & Farming
    }
    if matches!(
        block,
        BlockId::Torch
            | BlockId::Chest
            | BlockId::Furnace
            | BlockId::FurnaceLit
            | BlockId::CraftingTable
            | BlockId::Bed
            | BlockId::Door
            | BlockId::Ladder
            | BlockId::Tnt
            | BlockId::RustStone
            | BlockId::RustStoneWireLit
            | BlockId::RustStoneLamp
            | BlockId::RustStoneLampLit
            | BlockId::Lever
            | BlockId::LeverOn
            | BlockId::Button
            | BlockId::ButtonPressed
            | BlockId::PressurePlate
            | BlockId::PressurePlatePressed
    ) {
        return 4; // Utility & Ruststone
    }
    if matches!(
        block,
        BlockId::PigSpawnEgg
            | BlockId::CowSpawnEgg
            | BlockId::ChickenSpawnEgg
            | BlockId::SheepSpawnEgg
            | BlockId::VillagerSpawnEgg
            | BlockId::IronGolemSpawnEgg
            | BlockId::DolphinSpawnEgg
            | BlockId::FishSpawnEgg
            | BlockId::SpiderSpawnEgg
            | BlockId::FallenGuardianSpawnEgg
    ) {
        return 7; // Spawn Eggs
    }
    if !block.is_placeable() {
        return 5; // Materials, Ingots, Gems & Drops
    }
    6 // Building & Terrain Blocks
}

/// Merges compatible partial stacks and sorts `slots` in-place according to `mode`.
///
/// Preserves the exact item multiset (total count per `(block, meta_id)` for stackables and
/// per `(block, durability, meta_id)` for damageables), so server-authoritative conservation
/// checks always accept the result. Returns `true` if any slot changed.
pub fn sort_slots(slots: &mut [Option<ItemStack>], mode: SortMode) -> bool {
    let original: Vec<Option<ItemStack>> = slots.to_vec();

    let mut stackable_totals: HashMap<(BlockId, u32), u32> = HashMap::new();
    let mut damageables: Vec<ItemStack> = Vec::new();

    for st in slots.iter().flatten() {
        if st.block == BlockId::Air || st.count == 0 {
            continue;
        }
        if st.block.max_durability() > 0 {
            damageables.push(*st);
        } else {
            *stackable_totals.entry((st.block, st.meta_id)).or_insert(0) += st.count as u32;
        }
    }

    let mut merged: Vec<ItemStack> = Vec::with_capacity(slots.len());
    for (&(block, meta_id), &total) in &stackable_totals {
        let mut rem = total;
        while rem > 0 {
            let take = rem.min(64) as u8;
            merged.push(ItemStack::with_meta(block, take, 0, meta_id));
            rem -= take as u32;
        }
    }
    merged.extend(damageables);

    // DLACZEGO: Merging identical stackables into <=64 chunks can only reduce or keep the
    // number of occupied slots, so `merged.len() <= slots.len()` always holds.
    debug_assert!(merged.len() <= slots.len());

    let mut total_per_key: HashMap<(BlockId, u32), u32> = HashMap::new();
    for st in &merged {
        *total_per_key.entry((st.block, st.meta_id)).or_insert(0) += st.count as u32;
    }

    merged.sort_by(|a, b| compare_stacks(a, b, mode, &total_per_key));

    for (i, slot) in slots.iter_mut().enumerate() {
        *slot = merged.get(i).copied();
    }

    slots != original.as_slice()
}

fn compare_stacks(
    a: &ItemStack,
    b: &ItemStack,
    mode: SortMode,
    total_per_key: &HashMap<(BlockId, u32), u32>,
) -> Ordering {
    let primary = match mode {
        SortMode::Category => item_sort_category(a.block)
            .cmp(&item_sort_category(b.block))
            .then_with(|| a.block.to_u8().cmp(&b.block.to_u8())),
        SortMode::Name => a
            .block
            .display_name()
            .to_ascii_lowercase()
            .cmp(&b.block.display_name().to_ascii_lowercase())
            .then_with(|| a.block.to_u8().cmp(&b.block.to_u8())),
        SortMode::Count => {
            let ta = total_per_key.get(&(a.block, a.meta_id)).copied().unwrap_or(0);
            let tb = total_per_key.get(&(b.block, b.meta_id)).copied().unwrap_or(0);
            tb.cmp(&ta)
                .then_with(|| item_sort_category(a.block).cmp(&item_sort_category(b.block)))
                .then_with(|| a.block.to_u8().cmp(&b.block.to_u8()))
        }
    };

    primary
        .then_with(|| a.meta_id.cmp(&b.meta_id))
        .then_with(|| b.count.cmp(&a.count))
        .then_with(|| b.durability.cmp(&a.durability))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn multiset(slots: &[Option<ItemStack>]) -> (HashMap<(BlockId, u32), u32>, HashMap<(BlockId, u16, u32), u32>) {
        let mut stackables = HashMap::new();
        let mut damageables = HashMap::new();
        for st in slots.iter().flatten() {
            if st.block == BlockId::Air || st.count == 0 {
                continue;
            }
            if st.block.max_durability() > 0 {
                *damageables.entry((st.block, st.durability, st.meta_id)).or_insert(0) += st.count as u32;
            } else {
                *stackables.entry((st.block, st.meta_id)).or_insert(0) += st.count as u32;
            }
        }
        (stackables, damageables)
    }

    #[test]
    fn sort_merges_partial_stacks_and_conserves_multiset() {
        let mut slots = [None; 9];
        slots[0] = Some(ItemStack::new(BlockId::Cobblestone, 40));
        slots[2] = Some(ItemStack::new(BlockId::Dirt, 10));
        slots[4] = Some(ItemStack::new(BlockId::Cobblestone, 35));
        slots[6] = Some(ItemStack::with_meta(BlockId::Cobblestone, 5, 0, 42));
        slots[7] = Some(ItemStack::with_durability(BlockId::IronPickaxe, 1, 50));
        slots[8] = Some(ItemStack::with_durability(BlockId::IronPickaxe, 1, 200));

        let before = multiset(&slots);
        let changed = sort_slots(&mut slots, SortMode::Category);
        assert!(changed);
        assert_eq!(before, multiset(&slots));

        // Tools come before blocks in Category mode, higher durability first.
        assert_eq!(slots[0], Some(ItemStack::with_durability(BlockId::IronPickaxe, 1, 200)));
        assert_eq!(slots[1], Some(ItemStack::with_durability(BlockId::IronPickaxe, 1, 50)));

        // Cobblestone (meta 0) merged 40 + 35 = 64 + 11; meta 42 kept separate.
        let cobble_meta0: Vec<u8> = slots
            .iter()
            .flatten()
            .filter(|s| s.block == BlockId::Cobblestone && s.meta_id == 0)
            .map(|s| s.count)
            .collect();
        assert_eq!(cobble_meta0, vec![64, 11]);
        assert!(slots.iter().flatten().any(|s| s.block == BlockId::Cobblestone && s.meta_id == 42 && s.count == 5));

        // Second sort is a no-op (idempotent).
        assert!(!sort_slots(&mut slots, SortMode::Category));
    }

    #[test]
    fn sort_modes_order_expectedly() {
        let mut slots = [
            Some(ItemStack::new(BlockId::Stone, 12)),
            Some(ItemStack::new(BlockId::Apple, 60)),
            Some(ItemStack::new(BlockId::DiamondSword, 1)),
            None,
        ];

        assert!(sort_slots(&mut slots, SortMode::Category));
        assert_eq!(slots[0].map(|s| s.block), Some(BlockId::DiamondSword));
        assert_eq!(slots[1].map(|s| s.block), Some(BlockId::Apple));
        assert_eq!(slots[2].map(|s| s.block), Some(BlockId::Stone));

        assert!(sort_slots(&mut slots, SortMode::Count));
        assert_eq!(slots[0].map(|s| s.block), Some(BlockId::Apple));
        assert_eq!(slots[1].map(|s| s.block), Some(BlockId::Stone));
        assert_eq!(slots[2].map(|s| s.block), Some(BlockId::DiamondSword));

        assert!(sort_slots(&mut slots, SortMode::Name));
        let names: Vec<String> = slots
            .iter()
            .flatten()
            .map(|s| s.block.display_name().to_ascii_lowercase())
            .collect();
        let mut expected = names.clone();
        expected.sort();
        assert_eq!(names, expected);
    }

    #[test]
    fn sort_empty_returns_false() {
        let mut slots = [None; 27];
        assert!(!sort_slots(&mut slots, SortMode::Category));
    }
}
