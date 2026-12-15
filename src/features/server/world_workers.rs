//! Pule wątków roboczych ładowania/generacji/kompresji `flate2` oraz zapisu chunków w tle dla `ServerWorld`.
//! Wszystkie odgałęzienia wielowątkowości sterowane są przez `capabilities().supports_threads` bez użycia `#[cfg]`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::core::math::IVec3;
use crate::features::net::protocol::PortalLinkEntry;
use crate::features::world::region_file::ChunkMeta;
use crate::features::world::{
    encode_chunk_payload, ChestData, Chunk, DimensionId, FurnaceData, SavedWorldEntities,
    WorldGeneratorType,
};
use crate::platform::threading::{background_gen_thread_count, configure_worker_thread_affinity};
use crate::platform::traits::capabilities;

use super::persistence::{LevelMeta, WorldPersistence};
use super::persistence_regions::RegionBatchEntry;

const SAVE_QUEUE_CAPACITY: usize = 512;

pub(super) enum ChunkWorkerJob {
    LoadOrGenerate {
        dim: DimensionId,
        cx: i32,
        cz: i32,
        seed: u32,
        generator_type: WorldGeneratorType,
    },
    Recompress {
        dim: DimensionId,
        cx: i32,
        cz: i32,
        edit_seq: u64,
        blocks: Arc<Vec<u8>>,
        biomes: Arc<[u8; 256]>,
        fluid_meta: Option<Arc<Vec<u8>>>,
    },
}

pub(super) enum ChunkWorkerResult {
    Loaded {
        dim: DimensionId,
        chunk: Chunk,
        meta: ChunkMeta,
        compressed: Option<Arc<Vec<u8>>>,
    },
    Compressed {
        dim: DimensionId,
        cx: i32,
        cz: i32,
        edit_seq: u64,
        compressed: Arc<Vec<u8>>,
    },
}

pub(super) enum SaveWorkerJob {
    LevelMeta(LevelMeta),
    RegionBatch {
        dim: DimensionId,
        rx: i32,
        rz: i32,
        entries: Vec<RegionBatchEntry>,
    },
    Portals {
        next_portal_id: u32,
        entries: Vec<PortalLinkEntry>,
    },
    Containers {
        chests: HashMap<(DimensionId, IVec3), ChestData>,
        furnaces: HashMap<(DimensionId, IVec3), FurnaceData>,
    },
    Entities(SavedWorldEntities),
    AtomicFiles(Vec<(PathBuf, Vec<u8>)>),
    Flush(Sender<Result<(), String>>),
}

impl SaveWorkerJob {
    pub(super) fn execute(&self, persistence: &WorldPersistence) -> Result<(), String> {
        match self {
            Self::LevelMeta(meta) => persistence.save_level_meta(meta),
            Self::RegionBatch {
                dim,
                rx,
                rz,
                entries,
            } => persistence.save_region_batch(*dim, *rx, *rz, entries),
            Self::Portals {
                next_portal_id,
                entries,
            } => persistence.save_portals(*next_portal_id, entries),
            Self::Containers { chests, furnaces } => {
                persistence.save_containers(chests, furnaces)
            }
            Self::Entities(entities) => persistence.save_entities(entities),
            Self::AtomicFiles(files) => {
                for (path, bytes) in files {
                    crate::platform::storage::write_file(path, bytes).map_err(|e| {
                        format!("failed to write '{}': {e}", path.display())
                    })?;
                }
                Ok(())
            }
            Self::Flush(_) => Ok(()),
        }
    }
}

pub(super) struct WorldWorkerPool {
    chunk_tx: Option<Sender<ChunkWorkerJob>>,
    chunk_rx: Option<Mutex<Receiver<ChunkWorkerResult>>>,
    save_tx: Option<SyncSender<SaveWorkerJob>>,
    handles: Vec<JoinHandle<()>>,
}

impl WorldWorkerPool {
    pub(super) fn new(persistence: WorldPersistence) -> Self {
        if !capabilities().supports_threads {
            return Self {
                chunk_tx: None,
                chunk_rx: None,
                save_tx: None,
                handles: Vec::new(),
            };
        }

        let num_threads = background_gen_thread_count().max(1);
        let precompress_on_load = matches!(persistence, WorldPersistence::Directory(_));
        let (req_tx, req_rx) = mpsc::channel::<ChunkWorkerJob>();
        let (res_tx, res_rx) = mpsc::channel::<ChunkWorkerResult>();
        let req_rx = Arc::new(Mutex::new(req_rx));
        let mut handles = Vec::with_capacity(num_threads + 1);

        for i in 0..num_threads {
            let rx_clone = Arc::clone(&req_rx);
            let tx_clone = res_tx.clone();
            let load_persistence = persistence.clone();
            if let Ok(handle) = std::thread::Builder::new()
                .name(format!("server_chunk_gen_{i}"))
                .spawn(move || {
                    configure_worker_thread_affinity(i, false);
                    while let Some(job) = rx_clone.lock().ok().and_then(|rx| rx.recv().ok()) {
                        let result = match job {
                            ChunkWorkerJob::LoadOrGenerate {
                                dim,
                                cx,
                                cz,
                                seed,
                                generator_type,
                            } => {
                                let (chunk, meta) = load_persistence
                                    .load_chunk_with_meta(dim, cx, cz)
                                    .unwrap_or_else(|| {
                                        (
                                            Chunk::generate_for_dimension(
                                                cx,
                                                cz,
                                                seed,
                                                generator_type,
                                                dim,
                                            ),
                                            ChunkMeta::default(),
                                        )
                                    });
                                // DLACZEGO: Singleplayer (`SaveSlot` / `Memory`) streams chunks
                                // zero-copy via `LocalChunkArc` and only compresses lazily if a
                                // remote LAN client connects, saving major CPU during terrain gen.
                                let compressed = if precompress_on_load {
                                    match encode_chunk_payload(
                                        &chunk.blocks,
                                        &chunk.biomes,
                                        chunk.fluid_meta.as_deref().map(Vec::as_slice),
                                    ) {
                                        Ok(bytes) => Some(Arc::new(bytes)),
                                        Err(err) => {
                                            crate::server_error!(
                                                "[SERVER] Failed to pre-compress loaded chunk ({}, {}, {:?}): {}",
                                                cx,
                                                cz,
                                                dim,
                                                err
                                            );
                                            None
                                        }
                                    }
                                } else {
                                    None
                                };
                                Some(ChunkWorkerResult::Loaded {
                                    dim,
                                    chunk,
                                    meta,
                                    compressed,
                                })
                            }
                            ChunkWorkerJob::Recompress {
                                dim,
                                cx,
                                cz,
                                edit_seq,
                                blocks,
                                biomes,
                                fluid_meta,
                            } => match encode_chunk_payload(
                                &blocks,
                                &biomes,
                                fluid_meta.as_deref().map(Vec::as_slice),
                            ) {
                                Ok(bytes) => Some(ChunkWorkerResult::Compressed {
                                    dim,
                                    cx,
                                    cz,
                                    edit_seq,
                                    compressed: Arc::new(bytes),
                                }),
                                Err(err) => {
                                    crate::server_error!(
                                        "[SERVER] Failed to re-compress chunk ({}, {}, {:?}): {}",
                                        cx,
                                        cz,
                                        dim,
                                        err
                                    );
                                    None
                                }
                            },
                        };
                        if let Some(res) = result {
                            if tx_clone.send(res).is_err() {
                                break;
                            }
                        }
                    }
                })
            {
                handles.push(handle);
            }
        }

        let (save_tx, save_rx) = mpsc::sync_channel::<SaveWorkerJob>(SAVE_QUEUE_CAPACITY);
        let save_persistence = persistence;
        if let Ok(save_handle) = std::thread::Builder::new()
            .name("server_chunk_save".to_string())
            .spawn(move || {
                configure_worker_thread_affinity(num_threads, false);
                let mut pending_err: Option<String> = None;
                while let Ok(job) = save_rx.recv() {
                    if let SaveWorkerJob::Flush(ack_tx) = job {
                        let res = match pending_err.take() {
                            Some(err) => Err(err),
                            None => Ok(()),
                        };
                        let _ = ack_tx.send(res);
                        continue;
                    }
                    if let Err(err) = job.execute(&save_persistence) {
                        crate::server_error!("[SERVER] Background save job failed: {}", err);
                        if pending_err.is_none() {
                            pending_err = Some(err);
                        }
                    }
                }
            })
        {
            handles.push(save_handle);
        }

        Self {
            chunk_tx: Some(req_tx),
            chunk_rx: Some(Mutex::new(res_rx)),
            save_tx: Some(save_tx),
            handles,
        }
    }

    #[inline]
    pub(super) fn is_threaded(&self) -> bool {
        self.chunk_tx.is_some()
    }

    pub(super) fn send_chunk_job(&self, job: ChunkWorkerJob) -> bool {
        self.chunk_tx
            .as_ref()
            .is_some_and(|tx| tx.send(job).is_ok())
    }

    pub(super) fn poll_chunk_results(&self, max: usize) -> Vec<ChunkWorkerResult> {
        let mut drained = Vec::with_capacity(max);
        if let Some(rx_mutex) = &self.chunk_rx {
            if let Ok(rx) = rx_mutex.lock() {
                while drained.len() < max {
                    match rx.try_recv() {
                        Ok(item) => drained.push(item),
                        Err(_) => break,
                    }
                }
            }
        }
        drained
    }

    pub(super) fn try_enqueue_save(&self, job: SaveWorkerJob) -> Result<(), SaveWorkerJob> {
        match &self.save_tx {
            Some(tx) => tx.try_send(job).map_err(|err| match err {
                mpsc::TrySendError::Full(j) | mpsc::TrySendError::Disconnected(j) => j,
            }),
            None => Err(job),
        }
    }

    pub(super) fn enqueue_save_blocking(&self, job: SaveWorkerJob) -> bool {
        self.save_tx
            .as_ref()
            .is_some_and(|tx| tx.send(job).is_ok())
    }

    pub(super) fn flush_saves(&self) -> Result<(), String> {
        let Some(tx) = &self.save_tx else {
            return Ok(());
        };
        let (ack_tx, ack_rx) = mpsc::channel();
        tx.send(SaveWorkerJob::Flush(ack_tx))
            .map_err(|_| "Background save worker disconnected".to_string())?;
        ack_rx
            .recv()
            .map_err(|_| "Background save worker failed to acknowledge flush".to_string())?
    }
}

impl Drop for WorldWorkerPool {
    fn drop(&mut self) {
        self.chunk_tx.take();
        self.save_tx.take();
        self.chunk_rx.take();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}
