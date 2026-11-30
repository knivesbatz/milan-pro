//! A persistent pool of worker threads for Film Emulation's passes.
//!
//! A frame of the film takes some twenty short parallel passes (each Gaussian is two, halation several). Spawning a
//! scope of threads for each costs about 0.7 ms on Windows with 16 threads, a third of a Preview frame's time, so the
//! passes hand their row bands to threads that live as long as the process instead. A call runs one band itself and
//! returns only when every band has finished, which is what lets the bands borrow the caller's data. A band runs at the
//! calling thread's priority: a render's below-normal stripes stay below normal (R19).
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send + 'static>;

struct Queue {
    jobs: Mutex<VecDeque<(Job, bool)>>,
    ready: Condvar,
}

fn queue() -> &'static Queue {
    static Q: OnceLock<&'static Queue> = OnceLock::new();
    Q.get_or_init(|| {
        let q: &'static Queue = Box::leak(Box::new(Queue { jobs: Mutex::new(VecDeque::new()), ready: Condvar::new() }));
        let n = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 32);
        for i in 0..n {
            let _ = std::thread::Builder::new().name(format!("milan-film-{i}")).spawn(move || worker(q));
        }
        q
    })
}

fn worker(q: &'static Queue) {
    let mut low = false;
    loop {
        let (job, want_low) = {
            let Ok(mut jobs) = q.jobs.lock() else { return };
            loop {
                if let Some(j) = jobs.pop_front() {
                    break j;
                }
                jobs = match q.ready.wait(jobs) {
                    Ok(j) => j,
                    Err(_) => return,
                };
            }
        };
        if want_low != low {
            set_priority(want_low);
            low = want_low;
        }
        job();
    }
}

#[cfg(windows)]
fn set_priority(low: bool) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL};
    // SAFETY: the pseudo-handle of the calling thread, as `proc::below_normal_thread` uses it.
    unsafe { SetThreadPriority(GetCurrentThread(), if low { THREAD_PRIORITY_BELOW_NORMAL } else { THREAD_PRIORITY_NORMAL }) };
}

#[cfg(not(windows))]
fn set_priority(_low: bool) {}

/// What a call is waiting for: the bands still running, and the first panic among them.
type Done = (Mutex<(usize, Option<Box<dyn std::any::Any + Send>>)>, Condvar);

/// Runs every job, the last on the calling thread and the others on the pool, and returns when all have finished;
/// a panic in any is resumed here.
pub fn run<'a>(mut jobs: Vec<Box<dyn FnOnce() + Send + 'a>>) {
    let Some(own) = jobs.pop() else { return };
    if jobs.is_empty() {
        return own();
    }
    let low = crate::proc::is_below_normal();
    let done: Arc<Done> = Arc::new((Mutex::new((jobs.len(), None)), Condvar::new()));
    let q = queue();
    {
        let Ok(mut queued) = q.jobs.lock() else {
            // A poisoned queue (a worker panicked holding it, which `catch_unwind` below prevents): run here.
            jobs.into_iter().for_each(|j| j());
            return own();
        };
        for job in jobs {
            let done = done.clone();
            let wrapped: Box<dyn FnOnce() + Send + 'a> = Box::new(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                let mut d = done.0.lock().unwrap_or_else(|e| e.into_inner());
                d.0 -= 1;
                if let Err(p) = r {
                    d.1.get_or_insert(p);
                }
                drop(d);
                done.1.notify_all();
            });
            // SAFETY: `run` does not return (normally or by unwinding: the wait below comes before any resume) until
            // every wrapped job has finished, so nothing a job borrows for 'a is used after 'a ends.
            let job: Job = unsafe { std::mem::transmute::<Box<dyn FnOnce() + Send + 'a>, Job>(wrapped) };
            queued.push_back((job, low));
        }
    }
    q.ready.notify_all();
    let mine = std::panic::catch_unwind(std::panic::AssertUnwindSafe(own));
    let mut d = done.0.lock().unwrap_or_else(|e| e.into_inner());
    while d.0 > 0 {
        d = done.1.wait(d).unwrap_or_else(|e| e.into_inner());
    }
    let panic = d.1.take();
    drop(d);
    if let Err(p) = mine {
        std::panic::resume_unwind(p);
    }
    if let Some(p) = panic {
        std::panic::resume_unwind(p);
    }
}
