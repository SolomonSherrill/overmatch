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

/// A cell of the `r`th ammo rack of tank `t` that burns or goes off (`filler`: that goes off):
/// of those, the one nearest their middle. Whatever the rack's layout (one block, or single rounds with cases and air
/// between them). None if nothing in it can.
pub fn rack_cell(sim: &crate::Sim, t: usize, r: usize, filler: bool) -> Option<usize> {
    use crate::tank::ModuleKind;
    let tank = sim.modules.get(t)?;
    let mut racks = tank
        .modules
        .iter()
        .filter(|m| m.kind == ModuleKind::AmmoRack);
    let owner = racks.nth(r)?.owner;
    let g = &sim.grid;
    let burns = |k: usize| {
        let m = sim.data.mat(g.mat[k]);
        if filler {
            m.detonates.is_some()
        } else {
            m.burns.is_some() || m.detonates.is_some()
        }
    };
    let cells: Vec<(usize, usize)> = (0..g.h)
        .flat_map(|j| (0..g.w).map(move |i| (i, j)))
        .filter(|&(i, j)| {
            let k = g.idx(i, j);
            g.owner[k] == owner && burns(k)
        })
        .collect();
    let n = cells.len() as f64;
    let (si, sj) = cells
        .iter()
        .fold((0.0, 0.0), |(a, b), &(i, j)| (a + i as f64, b + j as f64));
    let (ci, cj) = (si / n, sj / n);
    let d = |&(i, j): &(usize, usize)| (i as f64 - ci).powi(2) + (j as f64 - cj).powi(2);
    let best = cells.iter().min_by(|a, b| d(a).total_cmp(&d(b)))?;
    Some(g.idx(best.0, best.1))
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
