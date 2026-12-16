//! Work on many chunks shared out among threads. Native builds only: without the `native` feature
//! it is done one after the other, here. Either way each piece of work touches only what is its
//! own, and what comes of it is put together in the order of the pieces, so the number of threads
//! never shows in a result.

/// Waking the helpers and waiting for the last of them takes some 10 us, as long as it takes to
/// step this many cells alone.
#[cfg(feature = "native")]
const WORTH_IT: u64 = 8000;

/// Pieces taken at a time.
#[cfg(feature = "native")]
const AT_A_TIME: usize = 4;

/// Threads to work with, this one included, where the machine has as many to spare. (More bring
/// nothing: what is left is waiting for each other, and the slow cores of a Mac.)
#[cfg(feature = "native")]
const THREADS: usize = 4;

/// Do `work` on all of `jobs`, in parts of several. `cells`: about how many there are to step (or to
/// record, which takes about as long).
#[cfg(feature = "native")]
pub(crate) fn share<T: Send>(jobs: &mut [T], cells: u64, work: &(impl Fn(&mut [T]) + Sync)) {
    let threads = limit::get();
    let pool = if threads > 1 && !ALONE.get() && cells >= WORTH_IT {
        pool()
    } else {
        None
    };
    let Some(pool) = pool else {
        return work(jobs);
    };
    let parts = std::sync::Mutex::new(jobs.chunks_mut(AT_A_TIME));
    let take = || parts.lock().unwrap().next();
    let run = || {
        while let Some(part) = take() {
            work(part);
        }
    };
    pool.in_place_scope(|s| {
        for _ in 1..threads {
            s.spawn(|_| run());
        }
        run();
    });
}

#[cfg(not(feature = "native"))]
pub(crate) fn share<T>(jobs: &mut [T], _cells: u64, work: &impl Fn(&mut [T])) {
    work(jobs);
}

#[cfg(feature = "native")]
thread_local! {
    static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// From now on, what this thread steps it steps alone: the helpers are for something more urgent.
#[cfg(feature = "native")]
pub fn alone() {
    ALONE.set(true);
}

/// The helpers (none if the machine has no cores for them, or will not give any).
#[cfg(feature = "native")]
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    let build = || {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let helpers = (THREADS.max(limit::get()) - 1).min(cores - 1);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(helpers)
            .thread_name(|n| format!("sim helper {n}"));
        (helpers > 0).then(|| pool.build().ok()).flatten()
    };
    POOL.get_or_init(build).as_ref()
}

/// How many threads to use, for tests and measurements.
#[cfg(feature = "native")]
pub mod limit {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    static LIMIT: AtomicUsize = AtomicUsize::new(super::THREADS);

    pub fn get() -> usize {
        LIMIT.load(Relaxed)
    }

    pub fn set(threads: usize) {
        LIMIT.store(threads.max(1), Relaxed);
    }
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::limit;
    use crate::{GameData, SavedSetup, SimParams};

    /// With threads or without, a shot is the same to the last bit.
    #[test]
    fn the_number_of_threads_never_shows() {
        let data = GameData::embedded();
        let text = include_str!("../examples/setups/thick.ron");
        let setup = SavedSetup::from_ron(text).unwrap();
        let run = |threads: usize| {
            limit::set(threads);
            let mut sim = setup.start(&data, SimParams::test_range()).unwrap();
            let mut most = 0;
            while sim.report.outcome.is_none() {
                sim.step();
                most = most.max(sim.stepped);
            }
            assert!(
                most > 2 * super::WORTH_IT,
                "nothing to share out: {most} cells"
            );
            sim.state_hash()
        };
        let alone = run(1);
        for threads in [2, 4] {
            assert_eq!(run(threads), alone, "{threads} threads");
        }
        limit::set(super::THREADS);
    }
}
