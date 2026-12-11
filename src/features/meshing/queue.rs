//! Background chunk meshing worker pool (`AsyncMesher`) built on PAL threading hooks.
//! Uses a two-lane priority queue (urgent block edits vs background streaming) with per-chunk
//! monotonic sequencing so stale in-flight meshes never overwrite newer edits or block urgent jobs.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

use crate::features::world::DimensionId;
use crate::platform::capabilities;
use crate::platform::threading::{configure_worker_thread_affinity, worker_thread_count};

use super::culling::{build_chunk_mesh_from_job, build_chunk_mesh_from_job_limited};
use super::types::{ChunkMeshJob, Triangle};

type MeshResult = (u64, u64, DimensionId, (i32, i32), Vec<Triangle>);

struct QueuedMeshJob {
    generation: u64,
    seq: u64,
    job: ChunkMeshJob,
}

struct QueueState {
    urgent: VecDeque<QueuedMeshJob>,
    background: VecDeque<QueuedMeshJob>,
    latest_seq: HashMap<(DimensionId, (i32, i32)), u64>,
    generation: u64,
    next_seq: u64,
    closed: bool,
}

impl QueueState {
    fn new() -> Self {
        Self {
            urgent: VecDeque::new(),
            background: VecDeque::new(),
            latest_seq: HashMap::new(),
            generation: 0,
            next_seq: 0,
            closed: false,
        }
    }

    #[inline]
    fn allocate_seq(&mut self, dim: DimensionId, key: (i32, i32)) -> (u64, u64) {
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        self.latest_seq.insert((dim, key), seq);
        (self.generation, seq)
    }

    #[inline]
    fn remove_queued_for(&mut self, dim: DimensionId, key: (i32, i32)) {
        self.urgent
            .retain(|q| q.job.dimension != dim || q.job.key != key);
        self.background
            .retain(|q| q.job.dimension != dim || q.job.key != key);
    }

    #[inline]
    fn is_current(&self, job_gen: u64, seq: u64, dim: DimensionId, key: (i32, i32)) -> bool {
        job_gen == self.generation && self.latest_seq.get(&(dim, key)) == Some(&seq)
    }
}

pub struct AsyncMesher {
    queue: Arc<(Mutex<QueueState>, Condvar, Condvar)>,
    res_rx: Receiver<MeshResult>,
    res_tx: Sender<MeshResult>,
    worker_count: usize,
    max_triangles: Option<usize>,
}

impl Default for AsyncMesher {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn build_mesh_for_job(job: &ChunkMeshJob, max_triangles: Option<usize>) -> Vec<Triangle> {
    match max_triangles {
        Some(limit) => build_chunk_mesh_from_job_limited(job, limit),
        None => build_chunk_mesh_from_job(job),
    }
}

fn spawn_mesher_worker(
    name: String,
    affinity_idx: usize,
    urgent_only: bool,
    max_triangles: Option<usize>,
    queue: Arc<(Mutex<QueueState>, Condvar, Condvar)>,
    res_tx: Sender<MeshResult>,
) -> bool {
    std::thread::Builder::new()
        .name(name)
        .spawn(move || {
            configure_worker_thread_affinity(affinity_idx, true);

            let (lock, urgent_cvar, any_cvar) = &*queue;
            loop {
                let task = {
                    let Ok(mut state) = lock.lock() else {
                        break;
                    };
                    loop {
                        if state.closed {
                            break None;
                        }
                        // DLACZEGO: Dedicated urgent worker never picks up background streaming
                        // chunks so player block edits start within microseconds on another core
                        // even when all background workers are busy on heavy 128-high terrain.
                        let next_job = if urgent_only {
                            state.urgent.pop_front()
                        } else {
                            state
                                .urgent
                                .pop_front()
                                .or_else(|| state.background.pop_front())
                        };
                        if let Some(q) = next_job {
                            if !state.is_current(
                                q.generation,
                                q.seq,
                                q.job.dimension,
                                q.job.key,
                            ) {
                                continue;
                            }
                            break Some(q);
                        }
                        let cvar = if urgent_only { urgent_cvar } else { any_cvar };
                        state = match cvar.wait(state) {
                            Ok(guard) => guard,
                            Err(_) => break None,
                        };
                    }
                };

                let Some(q) = task else {
                    break;
                };
                let key = q.job.key;
                let dim = q.job.dimension;
                let mesh = build_mesh_for_job(&q.job, max_triangles);
                let still_current = lock
                    .lock()
                    .map_or(false, |s| s.is_current(q.generation, q.seq, dim, key));
                if !still_current {
                    continue;
                }
                if res_tx.send((q.generation, q.seq, dim, key, mesh)).is_err() {
                    break;
                }
            }
        })
        .is_ok()
}

impl AsyncMesher {
    pub fn new() -> Self {
        Self::with_max_triangles(capabilities().max_chunk_mesh_triangles)
    }

    pub fn with_max_triangles(max_triangles: Option<usize>) -> Self {
        Self::with_worker_count(max_triangles, worker_thread_count(1, 4, 1))
    }

    pub(crate) fn with_worker_count(max_triangles: Option<usize>, num_threads: usize) -> Self {
        let queue = Arc::new((Mutex::new(QueueState::new()), Condvar::new(), Condvar::new()));
        let (res_tx, res_rx) = std::sync::mpsc::channel::<MeshResult>();

        let mut worker_count = 0usize;
        for i in 0..num_threads {
            if spawn_mesher_worker(
                format!("chunk_mesh_{}", i),
                i,
                false,
                max_triangles,
                Arc::clone(&queue),
                res_tx.clone(),
            ) {
                worker_count += 1;
            }
        }
        if num_threads > 0
            && spawn_mesher_worker(
                "chunk_mesh_urgent".to_string(),
                num_threads,
                true,
                max_triangles,
                Arc::clone(&queue),
                res_tx.clone(),
            )
        {
            worker_count += 1;
        }

        Self {
            queue,
            res_rx,
            res_tx,
            worker_count,
            max_triangles,
        }
    }

    pub fn submit_job(&self, job: ChunkMeshJob) -> bool {
        self.submit_job_with_priority(job, false)
    }

    pub fn submit_urgent_job(&self, job: ChunkMeshJob) -> bool {
        self.submit_job_with_priority(job, true)
    }

    fn submit_job_with_priority(&self, job: ChunkMeshJob, urgent: bool) -> bool {
        let key = job.key;
        let dim = job.dimension;
        let (lock, urgent_cvar, any_cvar) = &*self.queue;
        let Ok(mut state) = lock.lock() else {
            return false;
        };
        if state.closed {
            return false;
        }
        let (generation, seq) = state.allocate_seq(dim, key);
        if self.worker_count == 0 {
            drop(state);
            let mesh = build_mesh_for_job(&job, self.max_triangles);
            return self.res_tx.send((generation, seq, dim, key, mesh)).is_ok();
        }
        // DLACZEGO: Drop superseded queued entries for the same chunk so rapid edits never
        // waste worker slots or wait behind their own older snapshots.
        state.remove_queued_for(dim, key);
        let entry = QueuedMeshJob {
            generation,
            seq,
            job,
        };
        if urgent {
            state.urgent.push_back(entry);
            urgent_cvar.notify_one();
            any_cvar.notify_one();
        } else {
            state.background.push_back(entry);
            any_cvar.notify_one();
        }
        true
    }

    /// Marks `(dim, key)` as freshly meshed synchronously on the caller thread, cancelling any
    /// queued background job and ensuring any already in-flight worker result is dropped on drain.
    pub fn record_sync_override(&self, dim: DimensionId, key: (i32, i32)) {
        let (lock, _, _) = &*self.queue;
        if let Ok(mut state) = lock.lock() {
            let _ = state.allocate_seq(dim, key);
            state.remove_queued_for(dim, key);
        }
    }

    pub fn drain_completed(&self) -> Vec<(DimensionId, (i32, i32), Vec<Triangle>)> {
        let mut completed = Vec::new();
        let (lock, _, _) = &*self.queue;
        let Ok(state) = lock.lock() else {
            return completed;
        };
        while let Ok((job_gen, seq, dim, key, mesh)) = self.res_rx.try_recv() {
            if state.is_current(job_gen, seq, dim, key) {
                completed.push((dim, key, mesh));
            }
        }
        completed
    }

    pub fn invalidate_pending(&mut self) {
        let (lock, _, _) = &*self.queue;
        if let Ok(mut state) = lock.lock() {
            state.generation = state.generation.wrapping_add(1);
            state.urgent.clear();
            state.background.clear();
            state.latest_seq.clear();
        }
        while self.res_rx.try_recv().is_ok() {}
    }

    /// Creates a zero-thread inert mesher when 3D world rendering uses an external GPU pipeline.
    pub fn disabled() -> Self {
        let queue = Arc::new((Mutex::new(QueueState::new()), Condvar::new(), Condvar::new()));
        let (res_tx, res_rx) = std::sync::mpsc::channel::<MeshResult>();
        Self {
            queue,
            res_rx,
            res_tx,
            worker_count: 0,
            max_triangles: None,
        }
    }
}

impl Drop for AsyncMesher {
    fn drop(&mut self) {
        let (lock, urgent_cvar, any_cvar) = &*self.queue;
        if let Ok(mut state) = lock.lock() {
            state.closed = true;
            state.urgent.clear();
            state.background.clear();
            urgent_cvar.notify_all();
            any_cvar.notify_all();
        }
    }
}
