//! Alokator sektorów 4 KiB typu Copy-on-Write dla plików regionów `.rcr`.
//! Rekonstruuje zajęte przedziały bezpośrednio z tabeli `SlotEntry` bez dodatkowych struktur na dysku.

use super::header::{SlotEntry, HEADER_SECTORS};

/// Śledzi zajęte przedziały sektorów `[start, end)` w pliku `.rcr` i przydziela wolne dziury metodą first-fit.
pub struct SectorAllocator {
    occupied: Vec<(u32, u32)>,
}

impl SectorAllocator {
    /// Buduje mapę zajętości ze wszystkich aktualnie zatwierdzonych slotów w nagłówku.
    pub fn from_committed_slots(slots: &[SlotEntry]) -> Self {
        // DLACZEGO: Traktujemy także nadpisywane w tej paczce sloty jako wciąż zajęte aż do atomowego
        // zapisu nowego nagłówka (Copy-on-Write). Awaria zasilania w połowie zapisu nowego payloadu
        // nigdy nie zamazuje poprzedniej poprawnej wersji chunka, a stare sektory zostaną odzyskane przy kolejnej paczce.
        let mut spans: Vec<(u32, u32)> = slots
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| {
                let len = s.sector_count();
                (s.offset_sectors, s.offset_sectors.saturating_add(len))
            })
            .collect();
        spans.sort_unstable_by_key(|&(start, _)| start);

        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(spans.len());
        for (start, end) in spans {
            if let Some(last) = merged.last_mut() {
                if start <= last.1 {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            merged.push((start, end));
        }
        Self { occupied: merged }
    }

    /// Przydziela ciągły blok `needed_sectors` sektorów (począwszy od `HEADER_SECTORS`) i oznacza go jako zajęty.
    pub fn allocate(&mut self, needed_sectors: u32) -> u32 {
        let needed = needed_sectors.max(1);
        let mut cursor = HEADER_SECTORS;
        for &(start, end) in &self.occupied {
            if start > cursor && start - cursor >= needed {
                let chosen = cursor;
                self.mark_occupied(chosen, chosen + needed);
                return chosen;
            }
            cursor = cursor.max(end);
        }
        let chosen = cursor;
        self.mark_occupied(chosen, chosen + needed);
        chosen
    }

    fn mark_occupied(&mut self, start: u32, end: u32) {
        let pos = self.occupied.partition_point(|&(s, _)| s < start);
        self.occupied.insert(pos, (start, end));
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.occupied.len());
        for (s, e) in self.occupied.drain(..) {
            if let Some(last) = merged.last_mut() {
                if s <= last.1 {
                    last.1 = last.1.max(e);
                    continue;
                }
            }
            merged.push((s, e));
        }
        self.occupied = merged;
    }
}
