//! Random-access file range reads, two-phase sector patching, and directory listing for PAL storage.
//! Isolates `wasm32` `WebVfs` vs native `std::fs::OpenOptions` and Vita `newlib` `fsync` quirks from `features/`.

use std::path::{Path, PathBuf};

/// Reads an exact byte range `[offset .. offset + buf.len())` from `path` without loading the entire file on native targets.
pub fn read_file_range(path: &Path, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    #[cfg(target_arch = "wasm32")]
    {
        let bytes = super::web::storage::vfs_read(path)?;
        let start = usize::try_from(offset)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "offset overflow"))?;
        let end = start
            .checked_add(buf.len())
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "range overflow"))?;
        let slice = bytes
            .get(start..end)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "short read"))?;
        buf.copy_from_slice(slice);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(buf)
    }
}

/// Applies two-phase in-place patches to `path` (creating it and extending to at least `min_len` if needed).
/// Writes all `body_patches` first, flushes/syncs data, then writes `header_patches` and syncs again.
pub fn write_file_patches(
    path: &Path,
    min_len: u64,
    body_patches: &[(u64, &[u8])],
    header_patches: &[(u64, &[u8])],
    sync: bool,
) -> std::io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = sync;
        let mut buf = super::web::storage::vfs_read(path).unwrap_or_default();
        let mut required = usize::try_from(min_len).unwrap_or(0);
        for &(off, data) in body_patches.iter().chain(header_patches.iter()) {
            let end = usize::try_from(off).unwrap_or(0).saturating_add(data.len());
            required = required.max(end);
        }
        if buf.len() < required {
            buf.resize(required, 0);
        }
        for &(off, data) in body_patches.iter().chain(header_patches.iter()) {
            let start = usize::try_from(off).unwrap_or(0);
            buf[start..start + data.len()].copy_from_slice(data);
        }
        super::web::storage::vfs_write(path, &buf)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::{Seek, SeekFrom, Write};

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;

        let cur_len = file.metadata()?.len();
        let mut target_len = cur_len.max(min_len);
        for &(off, data) in body_patches.iter().chain(header_patches.iter()) {
            target_len = target_len.max(off.saturating_add(data.len() as u64));
        }
        if target_len > cur_len {
            file.set_len(target_len)?;
        }

        for &(off, data) in body_patches {
            if !data.is_empty() {
                file.seek(SeekFrom::Start(off))?;
                file.write_all(data)?;
            }
        }
        file.flush()?;
        if sync && !body_patches.is_empty() {
            sync_file_data(&file);
        }

        for &(off, data) in header_patches {
            if !data.is_empty() {
                file.seek(SeekFrom::Start(off))?;
                file.write_all(data)?;
            }
        }
        file.flush()?;
        if sync && !header_patches.is_empty() {
            sync_file_data(&file);
        }
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn sync_file_data(file: &std::fs::File) {
    // DLACZEGO: VitaSDK `newlib` does not implement POSIX `fsync` on `ux0:` (`ENOSYS`);
    // ignoring unsupported sync errors keeps two-phase writes portable across desktop and handhelds.
    #[cfg(not(target_os = "vita"))]
    {
        let _ = file.sync_data();
    }
    #[cfg(target_os = "vita")]
    {
        let _ = file;
    }
}

/// Lists direct child file paths inside `dir` (returns empty vector if `dir` does not exist).
pub fn list_dir_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    #[cfg(target_arch = "wasm32")]
    {
        Ok(super::web::storage::vfs_list_dir(dir))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() {
                out.push(path);
            }
        }
        Ok(out)
    }
}

/// Recursively deletes a directory and all its contents on native targets or `WebVfs`.
pub fn remove_dir_all(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        super::web::storage::vfs_remove_dir_all(dir);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !dir.exists() {
            return Ok(());
        }
        std::fs::remove_dir_all(dir)
    }
}

/// Computes the total byte size of all files recursively inside `dir`.
pub fn dir_size_bytes(dir: &Path) -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        super::web::storage::vfs_dir_size_bytes(dir)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        fn walk(p: &Path) -> u64 {
            let Ok(entries) = std::fs::read_dir(p) else {
                return 0;
            };
            let mut total = 0u64;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    total = total.saturating_add(walk(&path));
                } else if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            }
            total
        }
        if dir.exists() {
            walk(dir)
        } else {
            0
        }
    }
}
