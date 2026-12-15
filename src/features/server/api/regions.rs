//! Przestrzenny menedżer regionów WorldGuard (`RegionManager`) z indeksowaniem po chunkach `O(1)`.
//! Obsługuje priorytety, dziedziczenie po rodzicu, regiony `__global__`, właścicieli/członków i komunikaty wejścia/wyjścia.

use std::collections::{HashMap, HashSet};

use crate::core::math::{IVec3, Vec3};
use crate::features::world::DimensionId;

use super::types::{OwnerId, RegionFlags, RegionShape};

pub const GLOBAL_REGION_ID: &str = "__global__";
const MAX_PARENT_DEPTH: usize = 8;

/// Nazwany obszar przestrzenny w konkretnym wymiarze z zestawem flag, priorytetem i listą członków.
#[derive(Clone, Debug)]
pub struct Region {
    pub id: String,
    pub owner: OwnerId,
    pub dimension: DimensionId,
    pub shape: RegionShape,
    pub flags: RegionFlags,
    pub priority: i32,
    pub parent: Option<String>,
    pub owners: HashSet<String>,
    pub members: HashSet<String>,
    pub greeting: Option<String>,
    pub farewell: Option<String>,
}

impl Region {
    pub fn new(
        id: impl Into<String>,
        owner: OwnerId,
        dimension: DimensionId,
        shape: RegionShape,
        flags: RegionFlags,
    ) -> Self {
        Self {
            id: id.into(),
            owner,
            dimension,
            shape,
            flags,
            priority: 0,
            parent: None,
            owners: HashSet::new(),
            members: HashSet::new(),
            greeting: None,
            farewell: None,
        }
    }

    pub fn is_member_or_owner(&self, nickname: &str) -> bool {
        let key = nickname.trim().to_ascii_lowercase();
        self.owners.contains(&key) || self.members.contains(&key)
    }
}

/// Indeksowany chunkowo rejestr regionów serwera oraz przynależności graczy do stref.
#[derive(Default)]
pub struct RegionManager {
    regions: HashMap<String, Region>,
    global_regions: HashMap<DimensionId, Region>,
    chunk_index: HashMap<(DimensionId, i32, i32), Vec<String>>,
    player_regions: HashMap<u32, HashSet<String>>,
    pub dirty: bool,
}

impl RegionManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Dodaje lub nadpisuje region i aktualizuje indeks chunkowy.
    pub fn define(&mut self, region: Region) {
        if region.owner == OwnerId::CORE {
            self.dirty = true;
        }
        if region.shape == RegionShape::Global || region.id.eq_ignore_ascii_case(GLOBAL_REGION_ID) {
            let mut g = region;
            g.id = GLOBAL_REGION_ID.to_string();
            g.shape = RegionShape::Global;
            self.global_regions.insert(g.dimension, g);
            return;
        }
        if self.regions.contains_key(&region.id) {
            self.remove(&region.id);
        }
        let (min_cx, max_cx, min_cz, max_cz) = region.shape.chunk_bounds();
        // DLACZEGO: Ograniczamy rozpiętość indeksowanych chunków dla ekstremalnie dużych sfer/pudeł,
        // aby przypadkowe podanie ±100_000 w skrypcie nie zawiesiło serwera alokacją milionów wpisów.
        let clamped_min_cx = min_cx.max(-512);
        let clamped_max_cx = max_cx.min(512);
        let clamped_min_cz = min_cz.max(-512);
        let clamped_max_cz = max_cz.min(512);
        for cx in clamped_min_cx..=clamped_max_cx {
            for cz in clamped_min_cz..=clamped_max_cz {
                self.chunk_index
                    .entry((region.dimension, cx, cz))
                    .or_default()
                    .push(region.id.clone());
            }
        }
        self.regions.insert(region.id.clone(), region);
    }

    /// Wygodny skrót do rejestracji prostopadłościennego regionu AABB.
    pub fn define_box(
        &mut self,
        owner: OwnerId,
        id: impl Into<String>,
        dimension: DimensionId,
        a: IVec3,
        b: IVec3,
        flags: RegionFlags,
    ) {
        self.define(Region::new(id, owner, dimension, RegionShape::aabb(a, b), flags));
    }

    /// Wygodny skrót do rejestracji sferycznego regionu.
    pub fn define_sphere(
        &mut self,
        owner: OwnerId,
        id: impl Into<String>,
        dimension: DimensionId,
        center: Vec3,
        radius: f32,
        flags: RegionFlags,
    ) {
        self.define(Region::new(
            id,
            owner,
            dimension,
            RegionShape::sphere(center, radius),
            flags,
        ));
    }

    /// Zwraca (lub tworzy) globalny region `__global__` dla danego wymiaru.
    pub fn global_mut(&mut self, dimension: DimensionId) -> &mut Region {
        self.dirty = true;
        self.global_regions.entry(dimension).or_insert_with(|| {
            Region::new(
                GLOBAL_REGION_ID,
                OwnerId::CORE,
                dimension,
                RegionShape::Global,
                RegionFlags::default(),
            )
        })
    }

    /// Usuwa pojedynczy region po identyfikatorze.
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(region) = self.regions.remove(id) else {
            return false;
        };
        if region.owner == OwnerId::CORE {
            self.dirty = true;
        }
        let (min_cx, max_cx, min_cz, max_cz) = region.shape.chunk_bounds();
        let clamped_min_cx = min_cx.max(-512);
        let clamped_max_cx = max_cx.min(512);
        let clamped_min_cz = min_cz.max(-512);
        let clamped_max_cz = max_cz.min(512);
        for cx in clamped_min_cx..=clamped_max_cx {
            for cz in clamped_min_cz..=clamped_max_cz {
                let key = (region.dimension, cx, cz);
                if let Some(bucket) = self.chunk_index.get_mut(&key) {
                    bucket.retain(|rid| rid != id);
                    if bucket.is_empty() {
                        self.chunk_index.remove(&key);
                    }
                }
            }
        }
        for set in self.player_regions.values_mut() {
            set.remove(id);
        }
        true
    }

    /// Usuwa wszystkie regiony należące do danego `OwnerId`. Zwraca liczbę usuniętych regionów.
    pub fn remove_by_owner(&mut self, owner: OwnerId) -> usize {
        let ids: Vec<String> = self
            .regions
            .values()
            .filter(|r| r.owner == owner)
            .map(|r| r.id.clone())
            .collect();
        let count = ids.len();
        for id in ids {
            self.remove(&id);
        }
        count
    }

    pub fn get(&self, id: &str) -> Option<&Region> {
        self.regions.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Region> {
        let r = self.regions.get_mut(id)?;
        if r.owner == OwnerId::CORE {
            self.dirty = true;
        }
        Some(r)
    }

    pub fn get_global(&self, dimension: DimensionId) -> Option<&Region> {
        self.global_regions.get(&dimension)
    }

    pub fn all_regions(&self) -> impl Iterator<Item = &Region> {
        self.regions.values().chain(self.global_regions.values())
    }

    pub fn len(&self) -> usize {
        self.regions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty() && self.global_regions.is_empty()
    }

    /// Zwraca posortowaną listę ID regionów zawierających punkt `pos` w danym wymiarze.
    pub fn regions_at_point(&self, dimension: DimensionId, pos: Vec3) -> Vec<String> {
        if self.regions.is_empty() {
            return Vec::new();
        }
        let cx = (pos.x.floor() as i32) >> 4;
        let cz = (pos.z.floor() as i32) >> 4;
        let Some(candidates) = self.chunk_index.get(&(dimension, cx, cz)) else {
            return Vec::new();
        };
        let mut matched: Vec<String> = candidates
            .iter()
            .filter(|rid| {
                self.regions
                    .get(rid.as_str())
                    .is_some_and(|r| r.shape.contains_point(pos))
            })
            .cloned()
            .collect();
        matched.sort();
        matched.dedup();
        matched
    }

    /// Zwraca posortowaną listę ID regionów zawierających blok `pos` w danym wymiarze.
    pub fn regions_at_block(&self, dimension: DimensionId, pos: IVec3) -> Vec<String> {
        if self.regions.is_empty() {
            return Vec::new();
        }
        let cx = pos.x >> 4;
        let cz = pos.z >> 4;
        let Some(candidates) = self.chunk_index.get(&(dimension, cx, cz)) else {
            return Vec::new();
        };
        let mut matched: Vec<String> = candidates
            .iter()
            .filter(|rid| {
                self.regions
                    .get(rid.as_str())
                    .is_some_and(|r| r.shape.contains_block(pos))
            })
            .cloned()
            .collect();
        matched.sort();
        matched.dedup();
        matched
    }

    /// Rozwiązuje pełne flagi pojedynczego regionu z dziedziczeniem po łańcuchu `parent` (z ochroną przed cyklem).
    fn resolve_region_flags(&self, start: &Region) -> RegionFlags {
        let mut out = start.flags;
        let mut cur_parent = start.parent.as_deref();
        for _ in 0..MAX_PARENT_DEPTH {
            let Some(pid) = cur_parent else {
                break;
            };
            let Some(parent) = self.regions.get(pid) else {
                break;
            };
            out.merge_fallback(&parent.flags);
            cur_parent = parent.parent.as_deref();
        }
        out
    }

    fn resolve_matches(&self, dimension: DimensionId, matched: &[&Region]) -> RegionFlags {
        let mut flags = RegionFlags::default();
        if !matched.is_empty() {
            let max_prio = matched.iter().map(|r| r.priority).max().unwrap_or(0);
            for r in matched.iter().filter(|r| r.priority == max_prio) {
                let resolved = self.resolve_region_flags(r);
                flags.merge_restrictive(&resolved);
            }
            // Flagi nieustawione w najwyższym priorytecie dziedziczą z niższych priorytetów w tym samym punkcie.
            let mut lower: Vec<&Region> = matched
                .iter()
                .copied()
                .filter(|r| r.priority < max_prio)
                .collect();
            lower.sort_by(|a, b| b.priority.cmp(&a.priority));
            for r in lower {
                let resolved = self.resolve_region_flags(r);
                flags.merge_fallback(&resolved);
            }
        }
        if let Some(global) = self.global_regions.get(&dimension) {
            flags.merge_fallback(&global.flags);
        }
        flags
    }

    /// Oblicza efektywne flagi (z priorytetami, dziedziczeniem i `__global__`) dla punktu w świecie.
    pub fn effective_flags_at_point(&self, dimension: DimensionId, pos: Vec3) -> RegionFlags {
        if self.regions.is_empty() && self.global_regions.is_empty() {
            return RegionFlags::default();
        }
        let cx = (pos.x.floor() as i32) >> 4;
        let cz = (pos.z.floor() as i32) >> 4;
        let mut matched = Vec::new();
        if let Some(candidates) = self.chunk_index.get(&(dimension, cx, cz)) {
            for rid in candidates {
                if let Some(region) = self.regions.get(rid.as_str()) {
                    if region.shape.contains_point(pos) {
                        matched.push(region);
                    }
                }
            }
        }
        self.resolve_matches(dimension, &matched)
    }

    /// Oblicza efektywne flagi (z priorytetami, dziedziczeniem i `__global__`) dla pozycji bloku.
    pub fn effective_flags_at_block(&self, dimension: DimensionId, pos: IVec3) -> RegionFlags {
        if self.regions.is_empty() && self.global_regions.is_empty() {
            return RegionFlags::default();
        }
        let cx = pos.x >> 4;
        let cz = pos.z >> 4;
        let mut matched = Vec::new();
        if let Some(candidates) = self.chunk_index.get(&(dimension, cx, cz)) {
            for rid in candidates {
                if let Some(region) = self.regions.get(rid.as_str()) {
                    if region.shape.contains_block(pos) {
                        matched.push(region);
                    }
                }
            }
        }
        self.resolve_matches(dimension, &matched)
    }

    /// Zwraca `true`, jeśli gracz `nickname` jest właścicielem lub członkiem najwyższego priorytetu regionu (lub jego rodzica) na bloku `pos`.
    pub fn is_member_or_owner_at_block(
        &self,
        dimension: DimensionId,
        pos: IVec3,
        nickname: &str,
    ) -> bool {
        let cx = pos.x >> 4;
        let cz = pos.z >> 4;
        let Some(candidates) = self.chunk_index.get(&(dimension, cx, cz)) else {
            return false;
        };
        let mut matched = Vec::new();
        for rid in candidates {
            if let Some(r) = self.regions.get(rid.as_str()) {
                if r.shape.contains_block(pos) {
                    matched.push(r);
                }
            }
        }
        let Some(max_prio) = matched.iter().map(|r| r.priority).max() else {
            return false;
        };
        for r in matched.into_iter().filter(|r| r.priority == max_prio) {
            if r.is_member_or_owner(nickname) {
                return true;
            }
            let mut cur_parent = r.parent.as_deref();
            for _ in 0..MAX_PARENT_DEPTH {
                let Some(pid) = cur_parent else {
                    break;
                };
                let Some(parent) = self.regions.get(pid) else {
                    break;
                };
                if parent.is_member_or_owner(nickname) {
                    return true;
                }
                cur_parent = parent.parent.as_deref();
            }
        }
        false
    }

    /// Zwraca `true`, jeśli chunk `(dimension, cx, cz)` przecina się z jakimkolwiek regionem chronionym przed trimem.
    pub fn chunk_intersects_any_region(&self, dimension: DimensionId, cx: i32, cz: i32) -> bool {
        let Some(candidates) = self.chunk_index.get(&(dimension, cx, cz)) else {
            return false;
        };
        candidates.iter().any(|rid| {
            self.regions
                .get(rid.as_str())
                .is_some_and(|r| r.flags.trim_protect != Some(false))
        })
    }

    /// Wczytuje listę trwałych regionów z binarnego pliku `regions.bin` bez oznaczania `dirty`.
    pub fn load_persistent_bytes(&mut self, bytes: &[u8]) -> Result<usize, String> {
        let loaded = super::regions_io::decode_regions(bytes)?;
        let count = loaded.len();
        for region in loaded {
            self.define(region);
        }
        self.dirty = false;
        Ok(count)
    }

    pub fn encode_persistent_bytes(&self) -> Vec<u8> {
        super::regions_io::encode_regions(self)
    }

    pub fn player_regions_snapshot(&self, player_id: u32) -> HashSet<String> {
        self.player_regions
            .get(&player_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn restore_player_regions(&mut self, player_id: u32, prev: HashSet<String>) {
        if prev.is_empty() {
            self.player_regions.remove(&player_id);
        } else {
            self.player_regions.insert(player_id, prev);
        }
    }

    pub fn update_player_regions(
        &mut self,
        player_id: u32,
        dimension: DimensionId,
        pos: Vec3,
    ) -> (Vec<String>, Vec<String>) {
        if self.regions.is_empty() && !self.player_regions.contains_key(&player_id) {
            return (Vec::new(), Vec::new());
        }
        let current_vec = self.regions_at_point(dimension, pos);
        let current: HashSet<String> = current_vec.into_iter().collect();
        let previous = self
            .player_regions
            .get(&player_id)
            .cloned()
            .unwrap_or_default();

        let mut entered: Vec<String> = current.difference(&previous).cloned().collect();
        let mut left: Vec<String> = previous.difference(&current).cloned().collect();
        entered.sort();
        left.sort();

        if current.is_empty() {
            self.player_regions.remove(&player_id);
        } else {
            self.player_regions.insert(player_id, current);
        }
        (entered, left)
    }

    pub fn clear_player(&mut self, player_id: u32) {
        self.player_regions.remove(&player_id);
    }
}
