//! Background chunk meshing worker pool (`AsyncMesher`) built on PAL threading hooks.
//! Uses a two-lane priority queue (urgent block edits vs background streaming) with per-chunk
//! monotonic sequencing so stale in-flight meshes never overwrite newer edits or block urgent jobs.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::features::world::DimensionId;
use crate::platform::capabilities;
use crate::platform::threading::{ChunkQueue, ChunkWork};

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
}

impl QueueState {
    fn new() -> Self {
        Self {
            urgent: VecDeque::new(),
            background: VecDeque::new(),
            latest_seq: HashMap::new(),
            generation: 0,
            next_seq: 0,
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
    queue: Arc<Mutex<QueueState>>,
    res_rx: Receiver<MeshResult>,
    res_tx: Sender<MeshResult>,
    workers: Option<ChunkQueue<()>>,
    urgent_worker: Option<ChunkQueue<()>>,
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

fn mesh_next(
    queue: &Mutex<QueueState>,
    urgent_only: bool,
    max_triangles: Option<usize>,
    res_tx: &Sender<MeshResult>,
) {
    let task = {
        let Ok(mut state) = queue.lock() else { return };
        if urgent_only {
            state.urgent.pop_front()
        } else {
            state
                .urgent
                .pop_front()
                .or_else(|| state.background.pop_front())
        }
    };
    let Some(q) = task else { return };
    let key = q.job.key;
    let dim = q.job.dimension;
    let mesh = build_mesh_for_job(&q.job, max_triangles);
    if queue
        .lock()
        .is_ok_and(|s| s.is_current(q.generation, q.seq, dim, key))
    {
        let _ = res_tx.send((q.generation, q.seq, dim, key, mesh));
    }
}

impl AsyncMesher {
    pub fn new() -> Self {
        Self::with_max_triangles(capabilities().max_chunk_mesh_triangles)
    }

    pub fn with_max_triangles(max_triangles: Option<usize>) -> Self {
        Self::with_workers(max_triangles, None)
    }

    #[cfg(test)]
    pub(crate) fn with_worker_count(max_triangles: Option<usize>, num_threads: usize) -> Self {
        Self::with_workers(max_triangles, Some(num_threads))
    }

    fn with_workers(max_triangles: Option<usize>, dedicated: Option<usize>) -> Self {
        let queue = Arc::new(Mutex::new(QueueState::new()));
        let (res_tx, res_rx) = std::sync::mpsc::channel();
        let process = |urgent_only| {
            let queue = Arc::clone(&queue);
            let tx = res_tx.clone();
            move |()| mesh_next(&queue, urgent_only, max_triangles, &tx)
        };
        let workers = match dedicated {
            Some(count) => ChunkQueue::dedicated_mesher(count, false, process(false)),
            None => ChunkQueue::new(ChunkWork::Mesh, process(false)),
        };
        // DLACZEGO: Block edits must start even when every streaming worker is busy.
        let urgent_worker = workers
            .as_ref()
            .and_then(|_| ChunkQueue::dedicated_mesher(1, true, process(true)));
        Self {
            queue,
            res_rx,
            res_tx,
            workers,
            urgent_worker,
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
        let Ok(mut state) = self.queue.lock() else {
            return false;
        };
        let (generation, seq) = state.allocate_seq(dim, key);
        let Some(workers) = &self.workers else {
            drop(state);
            let mesh = build_mesh_for_job(&job, self.max_triangles);
            return self.res_tx.send((generation, seq, dim, key, mesh)).is_ok();
        };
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
        } else {
            state.background.push_back(entry);
        }
        drop(state);
        let urgent_sent = urgent
            && self
                .urgent_worker
                .as_ref()
                .is_some_and(|tx| tx.send(()).is_ok());
        workers.send(()).is_ok() || urgent_sent
    }

    /// Marks `(dim, key)` as freshly meshed synchronously on the caller thread, cancelling any
    /// queued background job and ensuring any already in-flight worker result is dropped on drain.
    pub fn record_sync_override(&self, dim: DimensionId, key: (i32, i32)) {
        if let Ok(mut state) = self.queue.lock() {
            let _ = state.allocate_seq(dim, key);
            state.remove_queued_for(dim, key);
        }
    }

    pub fn drain_completed(&self) -> Vec<(DimensionId, (i32, i32), Vec<Triangle>)> {
        let mut completed = Vec::new();
        let Ok(state) = self.queue.lock() else {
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
        if let Ok(mut state) = self.queue.lock() {
            state.generation = state.generation.wrapping_add(1);
            state.urgent.clear();
            state.background.clear();
            state.latest_seq.clear();
        }
        while self.res_rx.try_recv().is_ok() {}
    }

    /// Creates a zero-thread inert mesher when 3D world rendering uses an external GPU pipeline.
    pub fn disabled() -> Self {
        Self::with_workers(None, Some(0))
    }
}

impl Drop for AsyncMesher {
    fn drop(&mut self) {
        self.invalidate_pending();
    }
}
