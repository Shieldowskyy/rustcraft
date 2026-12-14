//! Testy jednostkowe formatu plików regionów `.rcr`: współrzędne ujemne, zapis paczkowy CoW,
//! reużycie wolnych sektorów, detekcja uciętego pliku, usuwanie slotów i kompaktowanie.

use std::path::PathBuf;

use crate::core::coords::ChunkPos;

use super::*;

fn temp_region_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rustcraft_rcr_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn negative_and_positive_chunk_coordinates_map_reversibly() {
    for &(cx, cz) in &[(0, 0), (31, 31), (32, 0), (-1, -1), (-32, -32), (-33, 65)] {
        let (rx, rz) = region_coords(cx, cz);
        let idx = local_index(cx, cz);
        assert!(idx < REGION_CHUNKS);
        assert_eq!(chunk_pos_from_index(rx, rz, idx), ChunkPos::new(cx, cz));
        let fname = region_file_name(rx, rz);
        assert_eq!(parse_region_file_name(&fname), Some((rx, rz)));
    }
}

#[test]
fn single_and_batch_writes_roundtrip_payload_and_meta_with_cow_sector_reuse() {
    let dir = temp_region_dir("roundtrip");
    let (cx1, cz1) = (-33, -1);
    let (cx2, cz2) = (-64, -32);
    let (rx, rz) = region_coords(cx1, cz1);
    assert_eq!((rx, rz), region_coords(cx2, cz2));
    let path = dir.join(region_file_name(rx, rz));

    let p1 = vec![0xAA; 5000]; // 2 sectors
    let mut m1 = ChunkMeta {
        created_tick: 10,
        last_save_tick: 25,
        last_player_edit_tick: 20,
        inhabited_ticks: 600,
        player_edit_count: 4,
        flags: ChunkFlags::PLAYER_EDITED,
        ..ChunkMeta::default()
    };
    let p2 = vec![0x55; 2048]; // 1 sector
    let m2 = ChunkMeta {
        created_tick: 12,
        inhabited_ticks: 40,
        ..ChunkMeta::default()
    };

    write_chunk_batch(
        &path,
        rx,
        rz,
        &[
            RegionChunkUpdate {
                local_idx: local_index(cx1, cz1),
                payload: &p1,
                meta: m1,
            },
            RegionChunkUpdate {
                local_idx: local_index(cx2, cz2),
                payload: &p2,
                meta: m2,
            },
        ],
        true,
    )
    .unwrap();

    let (got_p1, got_m1) = read_chunk_slot(&path, cx1, cz1).unwrap().unwrap();
    assert_eq!(got_p1, p1);
    m1.payload_checksum = got_m1.payload_checksum;
    assert_eq!(got_m1, m1);
    assert!(got_m1.has_player_edits());

    let (got_p2, got_m2) = read_chunk_slot(&path, cx2, cz2).unwrap().unwrap();
    assert_eq!(got_p2, p2);
    assert!(!got_m2.has_player_edits());
    assert_eq!(got_m2.inhabited_ticks, 40);

    // Overwrite chunk 1 twice: 1st overwrite uses CoW (grows file by 2 sectors),
    // 2nd overwrite reuses the freed 2-sector hole so file size stops growing!
    let p1_v2 = vec![0xBB; 4500];
    write_single_chunk(&path, cx1, cz1, &p1_v2, m1, false).unwrap();
    let size_after_first_overwrite = std::fs::metadata(&path).unwrap().len();

    let p1_v3 = vec![0xCC; 4800];
    write_single_chunk(&path, cx1, cz1, &p1_v3, m1, false).unwrap();
    let size_after_second_overwrite = std::fs::metadata(&path).unwrap().len();
    assert_eq!(
        size_after_second_overwrite, size_after_first_overwrite,
        "CoW allocator must reuse previously freed sectors instead of growing unboundedly"
    );

    let (got_v3, _) = read_chunk_slot(&path, cx1, cz1).unwrap().unwrap();
    assert_eq!(got_v3, p1_v3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delete_slots_and_compact_reclaim_disk_space_and_detect_truncation() {
    let dir = temp_region_dir("compact");
    let path = dir.join(region_file_name(0, 0));

    write_single_chunk(&path, 1, 2, &vec![7u8; 9000], ChunkMeta::default(), false).unwrap();
    write_single_chunk(&path, 3, 4, &vec![9u8; 3000], ChunkMeta::default(), false).unwrap();

    let removed = delete_chunk_slots(&path, &[local_index(1, 2)], false).unwrap();
    assert_eq!(removed, 1);
    assert!(read_chunk_slot(&path, 1, 2).unwrap().is_none());

    let stats = compact_region_file(&path).unwrap();
    assert_eq!(stats.live_chunks, 1);
    assert!(stats.reclaimed_bytes() >= (3 * SECTOR_BYTES) as u64);
    assert_eq!(
        read_chunk_slot(&path, 3, 4).unwrap().unwrap().0,
        vec![9u8; 3000]
    );

    // Truncate payload mid-sector and verify corruption detection
    let truncated_len = (HEADER_BYTES + 512) as u64;
    let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_len(truncated_len).unwrap();
    drop(f);
    assert!(read_chunk_slot(&path, 3, 4).is_err());

    // Deleting last remaining slot + compact removes empty region file completely
    let _ = delete_chunk_slots(&path, &[local_index(3, 4)], false).unwrap();
    let empty_stats = compact_region_file(&path).unwrap();
    assert_eq!(empty_stats.live_chunks, 0);
    assert_eq!(empty_stats.bytes_after, 0);
    assert!(!path.exists());

    let _ = std::fs::remove_dir_all(&dir);
}
