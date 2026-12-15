//! Serializacja binarnego pliku `regions.bin` (format `RCRGN1`) dla trwałych regionów WorldGuard.
//! Obsługuje kształt (AABB/Sphere/Global), priorytety, dziedziczenie, właścicieli/członków, komunikaty i 14 flag.

use std::collections::HashSet;

use crate::core::math::{IVec3, Vec3};
use crate::features::world::DimensionId;

use super::regions::{Region, RegionManager};
use super::types::{OwnerId, RegionFlags, RegionShape};

const REGIONS_MAGIC: &[u8; 6] = b"RCRGN1";

fn push_str(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize) as u16;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&bytes[..len as usize]);
}

fn read_str(bytes: &[u8], off: &mut usize) -> Option<String> {
    let len = u16::from_le_bytes(bytes.get(*off..*off + 2)?.try_into().ok()?) as usize;
    *off += 2;
    let slice = bytes.get(*off..*off + len)?;
    *off += len;
    Some(String::from_utf8_lossy(slice).into_owned())
}

fn push_opt_str(buf: &mut Vec<u8>, s: &Option<String>) {
    match s {
        Some(v) => {
            buf.push(1);
            push_str(buf, v);
        }
        None => buf.push(0),
    }
}

fn read_opt_str(bytes: &[u8], off: &mut usize) -> Option<Option<String>> {
    let tag = *bytes.get(*off)?;
    *off += 1;
    if tag == 0 {
        Some(None)
    } else {
        Some(Some(read_str(bytes, off)?))
    }
}

fn encode_opt_bool(v: Option<bool>) -> u8 {
    match v {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }
}

fn decode_opt_bool(b: u8) -> Option<bool> {
    match b {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

fn encode_flags(buf: &mut Vec<u8>, f: &RegionFlags) {
    for v in [
        f.pvp,
        f.build,
        f.break_blocks,
        f.interact,
        f.fall_damage,
        f.hunger,
        f.tnt,
        f.fluid_flow,
        f.fire_spread,
        f.mob_spawning,
        f.chest_access,
        f.entry,
        f.exit,
        f.trim_protect,
    ] {
        buf.push(encode_opt_bool(v));
    }
}

fn decode_flags(bytes: &[u8], off: &mut usize) -> Option<RegionFlags> {
    let s = bytes.get(*off..*off + 14)?;
    *off += 14;
    Some(RegionFlags {
        pvp: decode_opt_bool(s[0]),
        build: decode_opt_bool(s[1]),
        break_blocks: decode_opt_bool(s[2]),
        interact: decode_opt_bool(s[3]),
        fall_damage: decode_opt_bool(s[4]),
        hunger: decode_opt_bool(s[5]),
        tnt: decode_opt_bool(s[6]),
        fluid_flow: decode_opt_bool(s[7]),
        fire_spread: decode_opt_bool(s[8]),
        mob_spawning: decode_opt_bool(s[9]),
        chest_access: decode_opt_bool(s[10]),
        entry: decode_opt_bool(s[11]),
        exit: decode_opt_bool(s[12]),
        trim_protect: decode_opt_bool(s[13]),
    })
}

/// Serializuje wszystkie trwałe regiony (`OwnerId::CORE`) z `RegionManager` do formatu `RCRGN1`.
pub fn encode_regions(mgr: &RegionManager) -> Vec<u8> {
    let persistent: Vec<&Region> = mgr
        .all_regions()
        .filter(|r| r.owner == OwnerId::CORE)
        .collect();
    let mut buf = Vec::with_capacity(16 + persistent.len() * 96);
    buf.extend_from_slice(REGIONS_MAGIC);
    buf.extend_from_slice(&(persistent.len() as u32).to_le_bytes());

    for r in persistent {
        push_str(&mut buf, &r.id);
        buf.push(r.dimension.to_u8());
        buf.extend_from_slice(&r.priority.to_le_bytes());
        push_opt_str(&mut buf, &r.parent);
        match r.shape {
            RegionShape::Aabb { min, max } => {
                buf.push(0);
                for v in [min.x, min.y, min.z, max.x, max.y, max.z] {
                    buf.extend_from_slice(&v.to_le_bytes());
                }
            }
            RegionShape::Sphere { center, radius } => {
                buf.push(1);
                for v in [center.x, center.y, center.z, radius] {
                    buf.extend_from_slice(&v.to_le_bytes());
                }
            }
            RegionShape::Global => {
                buf.push(2);
            }
        }
        encode_flags(&mut buf, &r.flags);
        buf.extend_from_slice(&(r.owners.len() as u16).to_le_bytes());
        for o in &r.owners {
            push_str(&mut buf, o);
        }
        buf.extend_from_slice(&(r.members.len() as u16).to_le_bytes());
        for m in &r.members {
            push_str(&mut buf, m);
        }
        push_opt_str(&mut buf, &r.greeting);
        push_opt_str(&mut buf, &r.farewell);
    }
    buf
}

/// Dekoduje plik `regions.bin` (`RCRGN1`) na listę regionów do załadowania w `RegionManager`.
pub fn decode_regions(bytes: &[u8]) -> Result<Vec<Region>, String> {
    if bytes.len() < 10 || &bytes[..6] != REGIONS_MAGIC {
        return Err("invalid regions.bin magic".to_string());
    }
    let count = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
    let mut off = 10usize;
    let mut out = Vec::with_capacity(count.min(4096));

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
    let rd_u16 = |b: &[u8], o: &mut usize| -> Option<u16> {
        let s = b.get(*o..*o + 2)?;
        *o += 2;
        Some(u16::from_le_bytes(s.try_into().ok()?))
    };

    for _ in 0..count {
        let id = read_str(bytes, &mut off).ok_or("truncated region id")?;
        let dim = DimensionId::from_u8(*bytes.get(off).ok_or("truncated dim")?);
        off += 1;
        let priority = rd_i32(bytes, &mut off).ok_or("truncated priority")?;
        let parent = read_opt_str(bytes, &mut off).ok_or("truncated parent")?;
        let shape_tag = *bytes.get(off).ok_or("truncated shape tag")?;
        off += 1;
        let shape = match shape_tag {
            0 => {
                let min = IVec3::new(
                    rd_i32(bytes, &mut off).ok_or("truncated min.x")?,
                    rd_i32(bytes, &mut off).ok_or("truncated min.y")?,
                    rd_i32(bytes, &mut off).ok_or("truncated min.z")?,
                );
                let max = IVec3::new(
                    rd_i32(bytes, &mut off).ok_or("truncated max.x")?,
                    rd_i32(bytes, &mut off).ok_or("truncated max.y")?,
                    rd_i32(bytes, &mut off).ok_or("truncated max.z")?,
                );
                RegionShape::aabb(min, max)
            }
            1 => {
                let center = Vec3::new(
                    rd_f32(bytes, &mut off).ok_or("truncated center.x")?,
                    rd_f32(bytes, &mut off).ok_or("truncated center.y")?,
                    rd_f32(bytes, &mut off).ok_or("truncated center.z")?,
                );
                let radius = rd_f32(bytes, &mut off).ok_or("truncated radius")?;
                RegionShape::sphere(center, radius)
            }
            2 => RegionShape::Global,
            _ => return Err(format!("unknown region shape tag {shape_tag}")),
        };
        let flags = decode_flags(bytes, &mut off).ok_or("truncated flags")?;
        let owner_cnt = rd_u16(bytes, &mut off).ok_or("truncated owner count")? as usize;
        let mut owners = HashSet::with_capacity(owner_cnt);
        for _ in 0..owner_cnt {
            owners.insert(read_str(bytes, &mut off).ok_or("truncated owner")?);
        }
        let member_cnt = rd_u16(bytes, &mut off).ok_or("truncated member count")? as usize;
        let mut members = HashSet::with_capacity(member_cnt);
        for _ in 0..member_cnt {
            members.insert(read_str(bytes, &mut off).ok_or("truncated member")?);
        }
        let greeting = read_opt_str(bytes, &mut off).ok_or("truncated greeting")?;
        let farewell = read_opt_str(bytes, &mut off).ok_or("truncated farewell")?;
        out.push(Region {
            id,
            owner: OwnerId::CORE,
            dimension: dim,
            shape,
            flags,
            priority,
            parent,
            owners,
            members,
            greeting,
            farewell,
        });
    }
    Ok(out)
}
