//! Wzorce bloków (`BlockPattern`, np. `60%stone,25%cobblestone,15%gravel`) oraz 256-bitowe maski (`BlockMask`,
//! np. `!air`, `grass,dirt`, `#solid`) dla pędzli `//brush` i komend sekcyjnych WorldEdit.

use crate::features::blocks::BlockId;

/// Sprawdza, czy `BlockId` reprezentuje blok mogący istnieć w tablicy wokseli chunka (a nie przedmiot/narzędzie).
#[inline]
pub fn is_voxel_block(b: BlockId) -> bool {
    b == BlockId::Air
        || b.is_placeable()
        || matches!(
            b,
            BlockId::DoorOpen
                | BlockId::RustStoneWireLit
                | BlockId::RustStoneLampLit
                | BlockId::LeverOn
                | BlockId::ButtonPressed
                | BlockId::PressurePlatePressed
        )
}

/// Rozpoznaje nazwę bloku wokseli (bez względu na wielkość liter, `minecraft:` i podkreślenia, np. `stone`, `diamond_block`, `air`).
pub fn parse_block_name(raw: &str) -> Option<BlockId> {
    let stripped = raw.trim().trim_start_matches("minecraft:");
    if stripped.is_empty() {
        return None;
    }
    if let Ok(num) = stripped.parse::<u8>() {
        let b = BlockId::from_u8(num);
        if (num == 0 || b != BlockId::Air) && is_voxel_block(b) {
            return Some(b);
        }
    }
    let needle = stripped.to_ascii_lowercase().replace(['_', '-', ' '], "");
    let alias = match needle.as_str() {
        "grassblock" => Some(BlockId::Grass),
        "cobble" => Some(BlockId::Cobblestone),
        "mossycobble" => Some(BlockId::MossyCobblestone),
        "oakplanks" | "woodplanks" => Some(BlockId::Planks),
        "oakwood" | "oaklog" | "log" => Some(BlockId::Wood),
        "oakleaves" => Some(BlockId::Leaves),
        _ => None,
    };
    if let Some(b) = alias {
        return Some(b);
    }
    for b in BlockId::VANILLA_ALL {
        if !is_voxel_block(b) {
            continue;
        }
        if b.variant_name().eq_ignore_ascii_case(&needle) {
            return Some(b);
        }
    }
    for id in 227..=255u8 {
        let b = BlockId::from_u8(id);
        if let BlockId::Custom(_) = b {
            let custom_norm = b.name_en().to_ascii_lowercase().replace(['_', '-', ' '], "");
            if !custom_norm.is_empty() && custom_norm == needle && is_voxel_block(b) {
                return Some(b);
            }
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeightedBlock {
    pub block: BlockId,
    pub cumulative: f32,
    pub weight: f32,
}

/// Ważony wzorzec bloków WorldEdit (pojedynczy blok lub lista `w%blok,w%blok`).
#[derive(Clone, Debug, PartialEq)]
pub struct BlockPattern {
    entries: Vec<WeightedBlock>,
    total_weight: f32,
}

impl BlockPattern {
    pub fn single(block: BlockId) -> Self {
        Self {
            entries: vec![WeightedBlock {
                block,
                cumulative: 1.0,
                weight: 1.0,
            }],
            total_weight: 1.0,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Empty block pattern.".to_string());
        }
        let mut entries = Vec::new();
        let mut total = 0.0f32;
        for part in trimmed.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let (weight, name_part) = if let Some((w_str, blk_str)) = part.split_once('%') {
                let w: f32 = w_str
                    .trim()
                    .parse()
                    .map_err(|_| format!("Invalid pattern weight '{w_str}' in '{part}'."))?;
                if !w.is_finite() || w <= 0.0 {
                    return Err(format!("Pattern weight must be positive in '{part}'."));
                }
                (w, blk_str.trim())
            } else {
                (1.0, part)
            };
            let block = parse_block_name(name_part)
                .ok_or_else(|| format!("Unknown voxel block '{name_part}'."))?;
            total += weight;
            entries.push(WeightedBlock {
                block,
                cumulative: total,
                weight,
            });
        }
        if entries.is_empty() || total <= 0.0 {
            return Err(format!("Invalid block pattern '{raw}'."));
        }
        Ok(Self {
            entries,
            total_weight: total,
        })
    }

    #[inline]
    pub fn as_single_block(&self) -> Option<BlockId> {
        (self.entries.len() == 1).then(|| self.entries[0].block)
    }

    /// Deterministyczne, bezalokacyjne losowanie bloku dla woksela `(wx, wy, wz)` i ziarna operacji `seed`.
    #[inline]
    pub fn sample(&self, wx: i32, wy: i32, wz: i32, seed: u64) -> BlockId {
        if self.entries.len() == 1 {
            return self.entries[0].block;
        }
        let mut h = seed
            ^ ((wx as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
            ^ ((wy as i64 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
            ^ ((wz as i64 as u64).wrapping_mul(0x94D0_49BB_1331_11EB));
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        let unit = ((h >> 40) as f32) * (1.0 / ((1u32 << 24) as f32));
        let pick = unit * self.total_weight;
        for entry in &self.entries {
            if pick < entry.cumulative {
                return entry.block;
            }
        }
        self.entries[self.entries.len() - 1].block
    }

    pub fn describe(&self) -> String {
        if let Some(single) = self.as_single_block() {
            return single.variant_name().to_string();
        }
        self.entries
            .iter()
            .map(|e| {
                let pct = (e.weight / self.total_weight * 100.0).round() as u32;
                format!("{pct}%{}", e.block.variant_name())
            })
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// 256-bitowa tablica dopasowań bloków (`O(1)` w pętli po wokselach).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockMask {
    bits: [u64; 4],
    label: String,
}

impl BlockMask {
    pub fn non_air() -> Self {
        let mut bits = [!0u64; 4];
        bits[0] &= !1u64;
        Self {
            bits,
            label: "!Air".to_string(),
        }
    }

    pub fn single(block: BlockId) -> Self {
        let mut bits = [0u64; 4];
        let id = block.to_u8();
        bits[(id >> 6) as usize] |= 1u64 << (id & 63);
        Self {
            bits,
            label: block.variant_name().to_string(),
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Empty block mask.".to_string());
        }
        let (negated, body) = if let Some(rest) = trimmed.strip_prefix('!') {
            (true, rest.trim())
        } else {
            (false, trimmed)
        };
        if body.is_empty() {
            return Err("Mask negation '!' requires block names or predicates.".to_string());
        }
        let mut bits = [0u64; 4];
        for token in body.split(',') {
            let tok = token.trim();
            if tok.is_empty() {
                continue;
            }
            match tok.to_ascii_lowercase().as_str() {
                "#solid" | "solid" => {
                    for id in 0..=255u8 {
                        if BlockId::from_u8(id).is_solid() {
                            bits[(id >> 6) as usize] |= 1u64 << (id & 63);
                        }
                    }
                }
                "#existing" | "#nonair" => {
                    for id in 1..=255u8 {
                        bits[(id >> 6) as usize] |= 1u64 << (id & 63);
                    }
                }
                "#liquid" | "#fluid" => {
                    for b in [BlockId::Water, BlockId::Lava] {
                        let id = b.to_u8();
                        bits[(id >> 6) as usize] |= 1u64 << (id & 63);
                    }
                }
                "#air" => {
                    bits[0] |= 1u64;
                }
                _ => {
                    let b = parse_block_name(tok)
                        .ok_or_else(|| format!("Unknown block or mask predicate '{tok}'."))?;
                    let id = b.to_u8();
                    bits[(id >> 6) as usize] |= 1u64 << (id & 63);
                }
            }
        }
        if negated {
            for word in &mut bits {
                *word = !*word;
            }
        }
        Ok(Self {
            bits,
            label: trimmed.to_string(),
        })
    }

    #[inline(always)]
    pub fn matches_u8(&self, block_u8: u8) -> bool {
        (self.bits[(block_u8 >> 6) as usize] >> (block_u8 & 63)) & 1 != 0
    }

    pub fn intersect(&self, other: &Self) -> Self {
        Self {
            bits: [
                self.bits[0] & other.bits[0],
                self.bits[1] & other.bits[1],
                self.bits[2] & other.bits[2],
                self.bits[3] & other.bits[3],
            ],
            label: format!("{} & {}", self.label, other.label),
        }
    }

    pub fn describe(&self) -> &str {
        &self.label
    }
}
