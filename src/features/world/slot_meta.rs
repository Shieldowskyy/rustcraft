//! Lekki nagłówek slotu Singleplayer (`SlotMeta`, format `RCSLOT1` w `saves/slot_<N>/slot_meta.bin`).
//! Przechowuje metadane świata, pełny stan gracza i licznik chunków, eliminując potrzebę wczytywania całego świata przy starcie i zapisie.

use std::path::{Path, PathBuf};

use crate::core::math::{IVec3, Vec3};
use crate::features::blocks::BlockId;
use crate::features::player::{GameMode, ItemStack, SavedPlayerData};
use crate::platform::storage::{file_exists, list_dir_files, read_file, write_file};

use super::biome::WorldGeneratorType;
use super::dimension::DimensionId;
use super::region_file::{parse_region_file_name, read_region_header};
use super::storage::save_slot_dir;
use super::weather::WeatherType;

const SLOT_META_MAGIC: &[u8; 7] = b"RCSLOT1";

/// Zwraca ścieżkę do pliku metadanych slotu katalogowego (`saves/slot_<slot>/slot_meta.bin`).
pub fn slot_meta_path(slot: u8) -> PathBuf {
    save_slot_dir(slot).join("slot_meta.bin")
}

/// Zwraca `true`, jeśli slot został już zapisany/skonwertowany do nowego formatu katalogowego `.rcr`.
pub fn slot_has_region_meta(slot: u8) -> bool {
    slot > 0 && file_exists(&slot_meta_path(slot))
}

/// Pełny nagłówek świata jednoosobowego zapisywany w `slot_meta.bin`.
#[derive(Clone, Debug)]
pub struct SlotMeta {
    pub seed: u32,
    pub gamemode: GameMode,
    pub generator_type: WorldGeneratorType,
    pub name: String,
    pub active_dimension: DimensionId,
    pub player_position: Vec3,
    pub world_spawn: Option<Vec3>,
    pub time_of_day: f32,
    pub weather_type: WeatherType,
    pub weather_timer: f32,
    pub chunk_count: u32,
    pub saved_player: Option<SavedPlayerData>,
}

fn push_item(buf: &mut Vec<u8>, item: &Option<ItemStack>) {
    if let Some(s) = item {
        buf.push(s.block.to_u8());
        buf.push(s.count);
        buf.extend_from_slice(&s.durability.to_le_bytes());
    } else {
        buf.extend_from_slice(&[0, 0, 0, 0]);
    }
}

fn read_item(bytes: &[u8], off: &mut usize) -> Option<Option<ItemStack>> {
    let sl = bytes.get(*off..*off + 4)?;
    *off += 4;
    let bid = BlockId::from_u8(sl[0]);
    let cnt = sl[1];
    let dur = u16::from_le_bytes([sl[2], sl[3]]);
    Some((bid != BlockId::Air && cnt > 0).then(|| ItemStack::with_durability(bid, cnt, dur)))
}

impl SlotMeta {
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(512);
        buf.extend_from_slice(SLOT_META_MAGIC);
        buf.extend_from_slice(&self.seed.to_le_bytes());
        buf.push(self.gamemode.to_u8());
        buf.push(self.generator_type.to_u8());
        buf.push(self.active_dimension.to_u8());

        let nb = self.name.as_bytes();
        let nlen = nb.len().min(255) as u8;
        buf.push(nlen);
        buf.extend_from_slice(&nb[..nlen as usize]);

        for f in [
            self.player_position.x,
            self.player_position.y,
            self.player_position.z,
        ] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        if let Some(sp) = self.world_spawn {
            buf.push(1);
            for f in [sp.x, sp.y, sp.z] {
                buf.extend_from_slice(&f.to_le_bytes());
            }
        } else {
            buf.push(0);
        }
        buf.extend_from_slice(&self.time_of_day.to_le_bytes());
        buf.push(match self.weather_type {
            WeatherType::Clear => 0,
            WeatherType::Rain => 1,
            WeatherType::Thunder => 2,
        });
        buf.extend_from_slice(&self.weather_timer.to_le_bytes());
        buf.extend_from_slice(&self.chunk_count.to_le_bytes());

        if let Some(ref p) = self.saved_player {
            buf.push(1);
            for f in [
                p.health,
                p.max_health,
                p.hunger,
                p.max_hunger,
                p.saturation,
                p.exhaustion,
                p.air,
            ] {
                buf.extend_from_slice(&f.to_le_bytes());
            }
            buf.push(p.selected_hotbar_slot);
            for it in p
                .hotbar
                .iter()
                .chain(p.main.iter())
                .chain(p.armor.iter())
                .chain(std::iter::once(&p.offhand))
            {
                push_item(&mut buf, it);
            }
            if let Some(sp) = p.spawn_point {
                buf.push(1);
                for v in [sp.x, sp.y, sp.z] {
                    buf.extend_from_slice(&v.to_le_bytes());
                }
            } else {
                buf.push(0);
            }
            buf.extend_from_slice(&p.fire_timer.to_le_bytes());
            buf.push(u8::from(p.jump_boost_amplifier.is_some()));
            buf.push(p.jump_boost_amplifier.unwrap_or(0));
            buf.extend_from_slice(&p.jump_boost_timer.to_le_bytes());
            push_item(&mut buf, &p.held_item);
        } else {
            buf.push(0);
        }
        buf
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < SLOT_META_MAGIC.len() + 20 || &bytes[..7] != SLOT_META_MAGIC {
            return Err("invalid slot_meta.bin magic".to_string());
        }
        let mut off = 7usize;
        let rd_u8 = |b: &[u8], o: &mut usize| -> Option<u8> {
            let v = *b.get(*o)?;
            *o += 1;
            Some(v)
        };
        let rd_u32 = |b: &[u8], o: &mut usize| -> Option<u32> {
            let s = b.get(*o..*o + 4)?;
            *o += 4;
            Some(u32::from_le_bytes(s.try_into().ok()?))
        };
        let rd_i32 = |b: &[u8], o: &mut usize| -> Option<i32> {
            let s = b.get(*o..*o + 4)?;
            *o += 4;
            Some(i32::from_le_bytes(s.try_into().ok()?))
        };
        let rd_f32 = |b: &[u8], o: &mut usize| -> Option<f32> {
            let s = b.get(*o..*o + 4)?;
            *o += 4;
            Some(f32::from_le_bytes(s.try_into().ok()?))
        };

        let seed = rd_u32(bytes, &mut off).ok_or("truncated seed")?;
        let gamemode = GameMode::from_u8(rd_u8(bytes, &mut off).ok_or("truncated gamemode")?);
        let generator_type =
            WorldGeneratorType::from_u8(rd_u8(bytes, &mut off).ok_or("truncated gen")?);
        let active_dimension =
            DimensionId::from_u8(rd_u8(bytes, &mut off).ok_or("truncated dim")?);
        let nlen = rd_u8(bytes, &mut off).ok_or("truncated name len")? as usize;
        let name_bytes = bytes.get(off..off + nlen).ok_or("truncated name")?;
        off += nlen;
        let name = if nlen > 0 {
            String::from_utf8_lossy(name_bytes).into_owned()
        } else {
            format!("World {seed}")
        };
        let player_position = Vec3::new(
            rd_f32(bytes, &mut off).ok_or("truncated px")?,
            rd_f32(bytes, &mut off).ok_or("truncated py")?,
            rd_f32(bytes, &mut off).ok_or("truncated pz")?,
        );
        let has_spawn = rd_u8(bytes, &mut off).ok_or("truncated has_spawn")? != 0;
        let world_spawn = if has_spawn {
            Some(Vec3::new(
                rd_f32(bytes, &mut off).ok_or("truncated sx")?,
                rd_f32(bytes, &mut off).ok_or("truncated sy")?,
                rd_f32(bytes, &mut off).ok_or("truncated sz")?,
            ))
        } else {
            None
        };
        let time_of_day = rd_f32(bytes, &mut off).ok_or("truncated time")?;
        let weather_type = match rd_u8(bytes, &mut off).ok_or("truncated weather")? {
            1 => WeatherType::Rain,
            2 => WeatherType::Thunder,
            _ => WeatherType::Clear,
        };
        let weather_timer = rd_f32(bytes, &mut off).ok_or("truncated wtimer")?;
        let chunk_count = rd_u32(bytes, &mut off).ok_or("truncated chunk_count")?;

        let has_player = rd_u8(bytes, &mut off).ok_or("truncated has_player")? != 0;
        let saved_player = if has_player {
            let health = rd_f32(bytes, &mut off).ok_or("truncated health")?;
            let max_health = rd_f32(bytes, &mut off).ok_or("truncated max_health")?;
            let hunger = rd_f32(bytes, &mut off).ok_or("truncated hunger")?;
            let max_hunger = rd_f32(bytes, &mut off).ok_or("truncated max_hunger")?;
            let saturation = rd_f32(bytes, &mut off).ok_or("truncated saturation")?;
            let exhaustion = rd_f32(bytes, &mut off).ok_or("truncated exhaustion")?;
            let air = rd_f32(bytes, &mut off).ok_or("truncated air")?;
            let selected_hotbar_slot = rd_u8(bytes, &mut off).ok_or("truncated slot")?;
            let mut hotbar = [None; 10];
            for s in &mut hotbar {
                *s = read_item(bytes, &mut off).ok_or("truncated hotbar")?;
            }
            let mut main = [None; 27];
            for s in &mut main {
                *s = read_item(bytes, &mut off).ok_or("truncated main")?;
            }
            let mut armor = [None; 4];
            for s in &mut armor {
                *s = read_item(bytes, &mut off).ok_or("truncated armor")?;
            }
            let offhand = read_item(bytes, &mut off).ok_or("truncated offhand")?;
            let has_bed = rd_u8(bytes, &mut off).unwrap_or(0) != 0;
            let spawn_point = if has_bed {
                Some(IVec3::new(
                    rd_i32(bytes, &mut off).ok_or("truncated bed x")?,
                    rd_i32(bytes, &mut off).ok_or("truncated bed y")?,
                    rd_i32(bytes, &mut off).ok_or("truncated bed z")?,
                ))
            } else {
                None
            };
            let fire_timer = rd_f32(bytes, &mut off).unwrap_or(0.0);
            let has_jb = rd_u8(bytes, &mut off).unwrap_or(0) != 0;
            let jb_val = rd_u8(bytes, &mut off).unwrap_or(0);
            let jump_boost_amplifier = has_jb.then_some(jb_val);
            let jump_boost_timer = rd_f32(bytes, &mut off).unwrap_or(0.0);
            let held_item = read_item(bytes, &mut off).unwrap_or(None);
            Some(SavedPlayerData {
                health,
                max_health,
                hunger,
                max_hunger,
                saturation,
                exhaustion,
                air,
                selected_hotbar_slot,
                hotbar,
                main,
                armor,
                offhand,
                spawn_point,
                fire_timer,
                jump_boost_amplifier,
                jump_boost_timer,
                held_item,
            })
        } else {
            None
        };

        Ok(Self {
            seed,
            gamemode,
            generator_type,
            name,
            active_dimension,
            player_position,
            world_spawn,
            time_of_day,
            weather_type,
            weather_timer,
            chunk_count,
            saved_player,
        })
    }

    pub fn read_from_slot(slot: u8) -> Result<Self, String> {
        let path = slot_meta_path(slot);
        let bytes = read_file(&path)
            .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
        Self::decode(&bytes)
    }

    pub fn write_to_slot(&self, slot: u8) -> Result<(), String> {
        let path = slot_meta_path(slot);
        write_file(&path, &self.encode())
            .map_err(|e| format!("failed to write '{}': {e}", path.display()))
    }
}

/// Zlicza wszystkie zapisane chunki w plikach `.rcr` w katalogu slotu (odczytując wyłącznie nagłówki).
pub fn count_region_chunks_in_dir(slot_dir: &Path) -> u32 {
    let mut total = 0u32;
    for dim_name in ["overworld", "rether"] {
        let rdir = slot_dir.join("region").join(dim_name);
        if let Ok(files) = list_dir_files(&rdir) {
            for path in files {
                let valid = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(parse_region_file_name)
                    .is_some();
                if valid {
                    if let Ok(Some(hdr)) = read_region_header(&path) {
                        total = total.saturating_add(hdr.live_chunk_count() as u32);
                    }
                }
            }
        }
    }
    total
}
