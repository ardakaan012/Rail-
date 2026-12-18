//! Job system: persistent workers, safe Rust, no per-frame allocation.
//!
//! - **Parallel jobs**: register a `Fn(index)` once (setup, allocates), then
//!   `run(job, n)` every frame. Indices are claimed from an atomic counter by
//!   the workers *and* the calling thread; two `Barrier`s fence the run.
//!   Jobs share data through what they own (`Arc<Mutex<..>>`, atomics, ...):
//!   borrowed data is not possible without `unsafe`, by design.
//! - **Background tasks**: `spawn(FnOnce)` on dedicated threads for loading
//!   and other off-frame work (boxes the task: setup/loading paths only).
//!
//! With zero workers everything runs inline on the caller.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;

type JobFn = Arc<dyn Fn(usize) + Send + Sync>;
type Task = Box<dyn FnOnce() + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobId(u32);

struct Shared {
    jobs: RwLock<Vec<JobFn>>,
    current: AtomicUsize,
    count: AtomicUsize,
    next: AtomicUsize,
    start: Barrier,
    end: Barrier,
    quit: AtomicBool,
}

fn work(sh: &Shared) {
    let f = {
        let jobs = sh.jobs.read().unwrap_or_else(|e| e.into_inner());
        jobs[sh.current.load(Ordering::Acquire)].clone()
    };
    let n = sh.count.load(Ordering::Acquire);
    loop {
        let i = sh.next.fetch_add(1, Ordering::Relaxed);
        if i >= n {
            break;
        }
        f(i);
    }
}

struct TaskQueue {
    q: Mutex<(VecDeque<Task>, bool)>,
    cv: Condvar,
    /// Tasks queued or running.
    busy: AtomicUsize,
}

pub struct JobSystem {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    tasks: Arc<TaskQueue>,
    task_threads: Vec<JoinHandle<()>>,
}

impl JobSystem {
    /// `workers` parallel-job threads (besides the caller) and
    /// `background` task threads.
    pub fn new(workers: usize, background: usize) -> Self {
        let shared = Arc::new(Shared {
            jobs: RwLock::new(Vec::new()),
            current: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            next: AtomicUsize::new(0),
            start: Barrier::new(workers + 1),
            end: Barrier::new(workers + 1),
            quit: AtomicBool::new(false),
        });
        let workers = (0..workers)
            .map(|i| {
                let sh = shared.clone();
                std::thread::Builder::new()
                    .name(format!("rail-job-{i}"))
                    .spawn(move || loop {
                        sh.start.wait();
                        if sh.quit.load(Ordering::Acquire) {
                            break;
                        }
                        work(&sh);
                        sh.end.wait();
                    })
                    .expect("spawn job worker")
            })
            .collect();
        let tasks = Arc::new(TaskQueue { q: Mutex::new((VecDeque::new(), false)), cv: Condvar::new(), busy: AtomicUsize::new(0) });
        let task_threads = (0..background)
            .map(|i| {
                let tq = tasks.clone();
                std::thread::Builder::new()
                    .name(format!("rail-task-{i}"))
                    .spawn(move || loop {
                        let task = {
                            let mut g = tq.q.lock().unwrap_or_else(|e| e.into_inner());
                            loop {
                                if let Some(t) = g.0.pop_front() {
                                    break Some(t);
                                }
                                if g.1 {
                                    break None;
                                }
                                g = tq.cv.wait(g).unwrap_or_else(|e| e.into_inner());
                            }
                        };
                        match task {
                            Some(t) => {
                                t();
                                tq.busy.fetch_sub(1, Ordering::AcqRel);
                            }
                            None => break,
                        }
                    })
                    .expect("spawn task thread")
            })
            .collect();
        Self { shared, workers, tasks, task_threads }
    }

    /// Total threads used by `run` (workers + caller).
    pub fn threads(&self) -> usize {
        self.workers.len() + 1
    }

    /// Register a parallel job (setup time; allocates).
    pub fn register(&self, f: impl Fn(usize) + Send + Sync + 'static) -> JobId {
        let mut jobs = self.shared.jobs.write().unwrap_or_else(|e| e.into_inner());
        jobs.push(Arc::new(f));
        JobId((jobs.len() - 1) as u32)
    }

    /// Run `job(i)` for every `i` in `0..n`, in parallel, and wait. No allocation.
    pub fn run(&self, job: JobId, n: usize) {
        let sh = &self.shared;
        sh.current.store(job.0 as usize, Ordering::Release);
        sh.count.store(n, Ordering::Release);
        sh.next.store(0, Ordering::Release);
        if self.workers.is_empty() {
            work(sh);
            return;
        }
        sh.start.wait();
        work(sh);
        sh.end.wait();
    }

    /// Queue a background task (loading, baking...). Runs inline if there
    /// are no background threads.
    pub fn spawn(&self, task: impl FnOnce() + Send + 'static) {
        if self.task_threads.is_empty() {
            task();
            return;
        }
        self.tasks.busy.fetch_add(1, Ordering::AcqRel);
        let mut g = self.tasks.q.lock().unwrap_or_else(|e| e.into_inner());
        g.0.push_back(Box::new(task));
        self.tasks.cv.notify_one();
    }

    /// Background tasks queued or running.
    pub fn pending_tasks(&self) -> usize {
        self.tasks.busy.load(Ordering::Acquire)
    }

    /// Block until all background tasks finished.
    pub fn wait_tasks(&self) {
        while self.pending_tasks() > 0 {
            std::thread::yield_now();
        }
    }
}

impl Drop for JobSystem {
    fn drop(&mut self) {
        if !self.workers.is_empty() {
            self.shared.quit.store(true, Ordering::Release);
            self.shared.start.wait();
            for w in self.workers.drain(..) {
                let _ = w.join();
            }
        }
        {
            let mut g = self.tasks.q.lock().unwrap_or_else(|e| e.into_inner());
            g.1 = true;
            self.tasks.cv.notify_all();
        }
        for t in self.task_threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn parallel_for_covers_every_index_once() {
        for workers in [0, 1, 3] {
            let js = JobSystem::new(workers, 0);
            let hits: Arc<Vec<AtomicU64>> = Arc::new((0..1000).map(|_| AtomicU64::new(0)).collect());
            let h = hits.clone();
            let job = js.register(move |i| {
                h[i].fetch_add(1, Ordering::Relaxed);
            });
            for _ in 0..5 {
                js.run(job, 1000);
            }
            assert!(hits.iter().all(|c| c.load(Ordering::Relaxed) == 5), "workers={workers}");
        }
    }

    #[test]
    fn several_jobs_and_background_tasks() {
        let js = JobSystem::new(2, 2);
        let sum = Arc::new(AtomicU64::new(0));
        let (a, b) = (sum.clone(), sum.clone());
        let j1 = js.register(move |i| {
            a.fetch_add(i as u64, Ordering::Relaxed);
        });
        let j2 = js.register(move |_| {
            b.fetch_add(1000, Ordering::Relaxed);
        });
        js.run(j1, 10); // 45
        js.run(j2, 3); // 3000
        assert_eq!(sum.load(Ordering::Relaxed), 3045);
        let done = Arc::new(AtomicU64::new(0));
        for _ in 0..20 {
            let d = done.clone();
            js.spawn(move || {
                d.fetch_add(1, Ordering::Relaxed);
            });
        }
        js.wait_tasks();
        assert_eq!(done.load(Ordering::Relaxed), 20);
    }
}
