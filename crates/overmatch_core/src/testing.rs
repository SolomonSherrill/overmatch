//! What the tests share: the cell sizes they run at, and running independent cases side by side.
//!
//! Standard is the official game (CLAUDE.md, Resolution settings): every test runs its sims at
//! Standard. Fine is kept honest by a slim cross-check: the head-on calibration against the
//! published figures and the key trend tests (thickness, angle, overmatch, hardness, liners,
//! spacing) run at every preset, through `cross_check`.
//!
//! The tests come in two tiers. The quick tier (nextest's `quick` profile, `cargo quick`) is for
//! working: Standard only, without the slowest tests. The full tier (`cargo full`, and plain
//! `cargo test`) runs every test, the cross-check at every preset, as before every push to main.

use crate::Resolution;

/// Is this the quick tier? (nextest tells each test which profile it runs in.)
pub fn quick() -> bool {
    std::env::var("NEXTEST_PROFILE").is_ok_and(|p| p == "quick")
}

/// The presets a test runs at: Standard.
pub fn presets() -> Vec<Resolution> {
    vec![Resolution::DEFAULT]
}

/// The presets the cross-check runs at: all of them, or in the quick tier Standard alone.
pub fn cross_check() -> Vec<Resolution> {
    let standard = |c: &f32| !quick() || *c == Resolution::DEFAULT.cell_mm;
    let all = Resolution::PRESETS.iter().map(|p| p.1).filter(standard);
    all.map(|cell_mm| Resolution { cell_mm }).collect()
}

/// The same as cell sizes, mm.
pub fn cells() -> Vec<f32> {
    presets().into_iter().map(|r| r.cell_mm).collect()
}

/// Threads a test may run its cases on (as many as nextest keeps free for it: see
/// `threads-required` in .config/nextest.toml).
pub const THREADS: usize = 4;

/// `f` of each item, on up to `THREADS` threads, in the order of the items. For a test's
/// independent cases (each a sim of its own), so that it takes a share of the cores rather than
/// one. What comes out does not depend on the threads.
#[cfg(not(target_arch = "wasm32"))]
pub fn par_map<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    use std::sync::Mutex;
    let n = items.len();
    let todo = Mutex::new(items.into_iter().enumerate());
    let done = Mutex::new((0..n).map(|_| None).collect::<Vec<Option<R>>>());
    let work = || loop {
        let Some((k, t)) = todo.lock().unwrap().next() else {
            return;
        };
        let r = f(t);
        done.lock().unwrap()[k] = Some(r);
    };
    std::thread::scope(|s| {
        let helpers: Vec<_> = (1..THREADS.min(n)).map(|_| s.spawn(work)).collect();
        work();
        for h in helpers {
            h.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
        }
    });
    let done = done.into_inner().unwrap();
    done.into_iter()
        .map(|r| r.expect("every item done"))
        .collect()
}
