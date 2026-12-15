//! Bazowe typy natywnego API serwera (`OwnerId`, `EventPriority`, `ListenerHandle`, `RegionShape`, `RegionFlags`).
//! Bez zależności od VM skryptowego ani `#[cfg]`.

use crate::core::math::{IVec3, Vec3};

/// Maksymalna głębokość rekurencyjnego wywoływania zdarzeń/komend skryptowych w `ServerCore`.
pub const MAX_SCRIPT_DEPTH: u8 = 8;

/// Identyfikator właściciela (pluginu, skryptu lub podsystemu), umożliwiający czysty hot-reload i unload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OwnerId(pub u32);

impl OwnerId {
    /// Właściciel zarezerwowany dla wbudowanego rdzenia silnika.
    pub const CORE: Self = Self(0);
}

/// Priorytet wywołania listenera w `EventBus` (od `Lowest` do `Highest`; `Monitor` jest wyłącznie do odczytu).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum EventPriority {
    Lowest = 0,
    Low = 1,
    #[default]
    Normal = 2,
    High = 3,
    Highest = 4,
    /// Wywoływany na końcu; nie może mutować zdarzenia ani zmieniać jego anulowania.
    Monitor = 5,
}

/// Unikalny uchwyt zarejestrowanego listenera zdarzeń.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ListenerHandle(pub u64);

/// Kształt przestrzenny chronionego lub skryptowanego regionu świata.
#[derive(Clone, Debug, PartialEq)]
pub enum RegionShape {
    /// Prostopadłościan o włącznych granicach blokowych `[min, max]`.
    Aabb { min: IVec3, max: IVec3 },
    /// Sfera wyśrodkowana w `center` o promieniu `radius` (w blokach).
    Sphere { center: Vec3, radius: f32 },
    /// Region globalny obejmujący cały wymiar (`__global__`).
    Global,
}

impl RegionShape {
    /// Tworzy znormalizowany `Aabb` niezależnie od kolejności współrzędnych `a` i `b`.
    pub fn aabb(a: IVec3, b: IVec3) -> Self {
        Self::Aabb {
            min: IVec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: IVec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    /// Tworzy `Sphere` o nieujemnym, skończonym promieniu.
    pub fn sphere(center: Vec3, radius: f32) -> Self {
        let r = if radius.is_finite() { radius.max(0.0) } else { 0.0 };
        Self::Sphere { center, radius: r }
    }

    /// Zwraca `true`, jeśli punkt świata (np. pozycja gracza) leży wewnątrz regionu.
    pub fn contains_point(&self, pos: Vec3) -> bool {
        match *self {
            Self::Aabb { min, max } => {
                let bx = pos.x.floor() as i32;
                let by = pos.y.floor() as i32;
                let bz = pos.z.floor() as i32;
                bx >= min.x
                    && bx <= max.x
                    && by >= min.y
                    && by <= max.y
                    && bz >= min.z
                    && bz <= max.z
            }
            Self::Sphere { center, radius } => {
                (pos - center).length_sq() <= radius * radius
            }
            Self::Global => true,
        }
    }

    /// Zwraca `true`, jeśli współrzędna bloku `pos` leży wewnątrz regionu.
    pub fn contains_block(&self, pos: IVec3) -> bool {
        match *self {
            Self::Aabb { min, max } => {
                pos.x >= min.x
                    && pos.x <= max.x
                    && pos.y >= min.y
                    && pos.y <= max.y
                    && pos.z >= min.z
                    && pos.z <= max.z
            }
            Self::Sphere { center, radius } => {
                let block_center = Vec3::new(
                    pos.x as f32 + 0.5,
                    pos.y as f32 + 0.5,
                    pos.z as f32 + 0.5,
                );
                (block_center - center).length_sq() <= radius * radius
            }
            Self::Global => true,
        }
    }

    /// Zwraca zakres chunków `(min_cx, max_cx, min_cz, max_cz)` przecinanych przez region.
    pub fn chunk_bounds(&self) -> (i32, i32, i32, i32) {
        match *self {
            Self::Aabb { min, max } => (min.x >> 4, max.x >> 4, min.z >> 4, max.z >> 4),
            Self::Sphere { center, radius } => {
                let min_x = (center.x - radius).floor() as i32;
                let max_x = (center.x + radius).ceil() as i32;
                let min_z = (center.z - radius).floor() as i32;
                let max_z = (center.z + radius).ceil() as i32;
                (min_x >> 4, max_x >> 4, min_z >> 4, max_z >> 4)
            }
            Self::Global => (0, -1, 0, -1),
        }
    }
}

/// Flagi reguł rozgrywki dla regionu (`None` = dziedzicz z rodzica / `__global__` / ustawień serwera).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionFlags {
    pub pvp: Option<bool>,
    pub build: Option<bool>,
    pub break_blocks: Option<bool>,
    pub interact: Option<bool>,
    pub fall_damage: Option<bool>,
    pub hunger: Option<bool>,
    pub tnt: Option<bool>,
    pub fluid_flow: Option<bool>,
    pub fire_spread: Option<bool>,
    pub mob_spawning: Option<bool>,
    pub chest_access: Option<bool>,
    pub entry: Option<bool>,
    pub exit: Option<bool>,
    pub trim_protect: Option<bool>,
}

impl RegionFlags {
    /// Łączy flagi dwóch nachodzących regionów o tym samym priorytecie — `Some(false)` ma pierwszeństwo.
    pub fn merge_restrictive(&mut self, other: &Self) {
        fn merge_opt(dst: &mut Option<bool>, src: Option<bool>) {
            match (*dst, src) {
                (Some(false), _) | (_, Some(false)) => *dst = Some(false),
                (None, Some(true)) => *dst = Some(true),
                _ => {}
            }
        }
        merge_opt(&mut self.pvp, other.pvp);
        merge_opt(&mut self.build, other.build);
        merge_opt(&mut self.break_blocks, other.break_blocks);
        merge_opt(&mut self.interact, other.interact);
        merge_opt(&mut self.fall_damage, other.fall_damage);
        merge_opt(&mut self.hunger, other.hunger);
        merge_opt(&mut self.tnt, other.tnt);
        merge_opt(&mut self.fluid_flow, other.fluid_flow);
        merge_opt(&mut self.fire_spread, other.fire_spread);
        merge_opt(&mut self.mob_spawning, other.mob_spawning);
        merge_opt(&mut self.chest_access, other.chest_access);
        merge_opt(&mut self.entry, other.entry);
        merge_opt(&mut self.exit, other.exit);
        merge_opt(&mut self.trim_protect, other.trim_protect);
    }

    /// Uzupełnia wyłącznie nieustawione (`None`) flagi wartościami z rodzica lub `__global__`.
    pub fn merge_fallback(&mut self, parent: &Self) {
        fn fill(dst: &mut Option<bool>, src: Option<bool>) {
            if dst.is_none() {
                *dst = src;
            }
        }
        fill(&mut self.pvp, parent.pvp);
        fill(&mut self.build, parent.build);
        fill(&mut self.break_blocks, parent.break_blocks);
        fill(&mut self.interact, parent.interact);
        fill(&mut self.fall_damage, parent.fall_damage);
        fill(&mut self.hunger, parent.hunger);
        fill(&mut self.tnt, parent.tnt);
        fill(&mut self.fluid_flow, parent.fluid_flow);
        fill(&mut self.fire_spread, parent.fire_spread);
        fill(&mut self.mob_spawning, parent.mob_spawning);
        fill(&mut self.chest_access, parent.chest_access);
        fill(&mut self.entry, parent.entry);
        fill(&mut self.exit, parent.exit);
        fill(&mut self.trim_protect, parent.trim_protect);
    }

    /// Ustawia flagę po nazwie (z `/rg flag <id> <flaga> <allow|deny|none>`).
    pub fn set_by_name(&mut self, name: &str, value: Option<bool>) -> bool {
        match name.trim().to_ascii_lowercase().as_str() {
            "pvp" => self.pvp = value,
            "build" | "place" => self.build = value,
            "break" | "break-blocks" | "break_blocks" => self.break_blocks = value,
            "use" | "interact" => self.interact = value,
            "fall-damage" | "fall_damage" => self.fall_damage = value,
            "hunger" => self.hunger = value,
            "tnt" | "explosions" => self.tnt = value,
            "fluid-flow" | "fluid_flow" | "water-flow" | "lava-flow" => self.fluid_flow = value,
            "fire-spread" | "fire_spread" => self.fire_spread = value,
            "mob-spawning" | "mob_spawning" => self.mob_spawning = value,
            "chest-access" | "chest_access" => self.chest_access = value,
            "entry" => self.entry = value,
            "exit" => self.exit = value,
            "trim-protect" | "trim_protect" => self.trim_protect = value,
            _ => return false,
        }
        true
    }

    /// Zwraca czytelne zestawienie ustawionych flag regionu.
    pub fn format_summary(&self) -> String {
        let pairs: [(&str, Option<bool>); 14] = [
            ("pvp", self.pvp),
            ("build", self.build),
            ("break", self.break_blocks),
            ("use", self.interact),
            ("fall-damage", self.fall_damage),
            ("hunger", self.hunger),
            ("tnt", self.tnt),
            ("fluid-flow", self.fluid_flow),
            ("fire-spread", self.fire_spread),
            ("mob-spawning", self.mob_spawning),
            ("chest-access", self.chest_access),
            ("entry", self.entry),
            ("exit", self.exit),
            ("trim-protect", self.trim_protect),
        ];
        let active: Vec<String> = pairs
            .into_iter()
            .filter_map(|(k, v)| v.map(|b| format!("{k}={}", if b { "allow" } else { "deny" })))
            .collect();
        if active.is_empty() {
            "(none)".to_string()
        } else {
            active.join(", ")
        }
    }
}
