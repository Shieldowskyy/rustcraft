//! Shares CPU-heavy chunk work across desktop worlds and renderers.
//! Smaller CPUs and mobile targets keep their dedicated workers and affinity rules.

use std::sync::mpsc::{self, SendError, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use super::{background_gen_thread_count, configure_worker_thread_affinity, worker_thread_count};

type Task = Box<dyn FnOnce() + Send>;
type Handler<J> = Arc<dyn Fn(J) + Send + Sync>;

pub(crate) enum ChunkWork {
    Server,
    Generate,
    Decode,
    Mesh,
}

pub(crate) enum ChunkQueue<J> {
    Shared {
        pool: &'static Sender<Task>,
        process: Arc<Handler<J>>,
    },
    Dedicated(Arc<Sender<J>>),
}

fn chunk_task<J: Send + 'static>(process: &Arc<Handler<J>>, job: J) -> Task {
    let queue = Arc::downgrade(process);
    Box::new(move || {
        // DLACZEGO: An active job owns its handler, never the queue's lifetime.
        // Dropping a world cancels its backlog even while earlier jobs are running.
        if let Some(run) = queue.upgrade().map(|owner| Arc::clone(owner.as_ref())) {
            run(job);
        }
    })
}

fn shared_threads(desktop: bool, logical: usize) -> Option<usize> {
    (desktop && logical > 8).then_some(logical)
}

fn shared_pool() -> Option<&'static Sender<Task>> {
    static POOL: OnceLock<Option<Arc<Sender<Task>>>> = OnceLock::new();
    POOL.get_or_init(|| {
        let logical = std::thread::available_parallelism().ok()?.get();
        let count = shared_threads(crate::platform::capabilities().is_desktop, logical)?;
        // DLACZEGO: Keep streaming off the foreground Rayon queue so a frame never
        // has to wait behind a backlog of terrain generation and compression jobs.
        spawn_workers("chunk", count, false, 0, |task: Task| {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
        })
    })
    .as_deref()
}

fn spawn_workers<J: Send + 'static>(
    name: &str,
    count: usize,
    mesher: bool,
    first_index: usize,
    process: impl Fn(J) + Send + Sync + 'static,
) -> Option<Arc<Sender<J>>> {
    if count == 0 {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    let tx = Arc::new(tx);
    let rx = Arc::new(Mutex::new(rx));
    let process = Arc::new(process);
    let mut started = 0;
    for i in first_index..first_index + count {
        let owner = Arc::downgrade(&tx);
        let rx = Arc::clone(&rx);
        let process = Arc::clone(&process);
        let worker = std::thread::Builder::new()
            .name(format!("{name}_{i}"))
            .spawn(move || {
                configure_worker_thread_affinity(i, mesher);
                loop {
                    let job = rx.lock().ok().and_then(|receiver| receiver.recv().ok());
                    let Some(job) = job else { break };
                    if owner.strong_count() == 0 {
                        break;
                    }
                    process(job);
                }
            });
        started += usize::from(worker.is_ok());
    }
    crate::log_debug!("WORLD", "Started {started} of {count} {name} workers");
    (started > 0).then_some(tx)
}

impl<J: Send + 'static> ChunkQueue<J> {
    pub(crate) fn new(
        kind: ChunkWork,
        process: impl Fn(J) + Send + Sync + 'static,
    ) -> Option<Self> {
        if let Some(pool) = shared_pool() {
            return Some(Self::Shared {
                pool,
                process: Arc::new(Arc::new(process)),
            });
        }
        let (name, count, mesher) = match kind {
            ChunkWork::Server => ("server_chunk_gen", background_gen_thread_count(), false),
            ChunkWork::Generate => ("chunk_gen", worker_thread_count(2, 6, 1), false),
            ChunkWork::Decode => ("net_chunk_dec", worker_thread_count(1, 2, 1), false),
            ChunkWork::Mesh => ("chunk_mesh", worker_thread_count(1, 4, 1), true),
        };
        spawn_workers(name, count, mesher, 0, process).map(Self::Dedicated)
    }

    pub(crate) fn dedicated_mesher(
        count: usize,
        urgent: bool,
        process: impl Fn(J) + Send + Sync + 'static,
    ) -> Option<Self> {
        let (name, first) = if urgent {
            ("chunk_mesh_urgent", 1)
        } else {
            ("chunk_mesh", 0)
        };
        spawn_workers(name, count, true, first, process).map(Self::Dedicated)
    }

    pub(crate) fn send(&self, job: J) -> Result<(), SendError<J>> {
        match self {
            Self::Dedicated(tx) => tx.send(job),
            Self::Shared { pool, process } => {
                let task = chunk_task(process, job);
                if let Err(disconnected) = pool.send(task) {
                    disconnected.0();
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn desktop_chunk_budget_uses_available_logical_cpus() {
        assert_eq!(shared_threads(true, 32), Some(32));
        assert_eq!(shared_threads(true, 16), Some(16));
        assert_eq!(shared_threads(true, 8), None);
        assert_eq!(shared_threads(false, 32), None);
    }

    #[test]
    fn dropping_a_queue_cancels_waiting_jobs_during_an_active_job() {
        let (tx, rx) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let process: Arc<Handler<u8>> = Arc::new(Arc::new(move |job| {
            tx.send(job).unwrap();
            if job == 1 {
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            }
        }));
        let running = std::thread::spawn(chunk_task(&process, 1));
        let queued = chunk_task(&process, 2);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        drop(process);
        queued();
        release.send(()).unwrap();
        running.join().unwrap();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn chunk_jobs_use_the_full_shared_pool() {
        let logical = std::thread::available_parallelism().unwrap().get();
        if !crate::platform::capabilities().is_desktop || logical <= 8 {
            assert!(shared_pool().is_none());
            return;
        }
        let pool = shared_pool().expect("desktop chunk workers");
        let count = logical.min(32);
        let (tx, rx) = mpsc::channel();
        let queues = [
            ChunkWork::Server,
            ChunkWork::Mesh,
            ChunkWork::Decode,
            ChunkWork::Generate,
        ]
        .map(|kind| {
            let tx = tx.clone();
            let queue = ChunkQueue::new(kind, move |()| {
                let (release, wait) = mpsc::channel::<()>();
                tx.send((std::thread::current().id(), release)).unwrap();
                let _ = wait.recv_timeout(Duration::from_secs(5));
            })
            .unwrap();
            assert!(matches!(&queue, ChunkQueue::Shared { pool: p, .. } if std::ptr::eq(*p, pool)));
            queue
        });
        for i in 0..count {
            queues[i % queues.len()].send(()).unwrap();
        }
        let mut active = std::collections::HashMap::new();
        for _ in 0..count {
            let (id, release) = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert!(active.insert(id, release).is_none());
        }
        assert_eq!(active.len(), count);
    }
}
