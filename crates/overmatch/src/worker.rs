//! Runs the sim ahead of the display: on its own thread on native builds, in slices between
//! frames otherwise. It takes orders and reports what comes out; the order of steps and
//! inputs is fixed by the order itself, never by timing.

use crate::shadow::Shadow;
use overmatch_core::recording::{Batch, Recording, Run};
use overmatch_core::session::Rerun;
use overmatch_core::{GameData, Input, InputLog, RangeSetup, Session, SimParams};
use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard};

/// Where a run begins.
#[derive(Clone)]
pub enum Origin {
    /// An untouched range.
    Fresh {
        data: Arc<GameData>,
        params: Box<SimParams>,
        setup: RangeSetup,
        seed: u64,
    },
    /// A world as it was (or will be) at the given step.
    At { base: Arc<Session>, step: u64 },
}

pub enum Order {
    /// Apply the inputs, then run and record until nothing moves. Replaces whatever was
    /// running.
    Run {
        id: u64,
        origin: Origin,
        inputs: Vec<Input>,
    },
    /// Run a log from the start and compare the full state at the given steps.
    Check {
        id: u64,
        data: Arc<GameData>,
        log: InputLog,
        hashes: Vec<(u64, u64)>,
    },
    /// Something large to free, away from the display.
    Discard(Box<dyn Any + Send>),
}

pub enum News {
    /// The inputs are applied; `base` is the world right after.
    Started {
        id: u64,
        base: Arc<Session>,
        rec: Box<Recording>,
        /// Steps that had to be run again to get to where the inputs were given.
        again: u64,
    },
    More {
        id: u64,
        batch: Batch,
    },
    Done {
        id: u64,
        end: Arc<Session>,
    },
    Checked {
        id: u64,
        same: bool,
    },
}

enum Task {
    Rewind {
        id: u64,
        session: Box<Session>,
        step: u64,
        from: u64,
        /// The start of the run it goes on from.
        base: Option<Arc<Session>>,
        inputs: Vec<Input>,
    },
    Run {
        id: u64,
        run: Box<Run>,
    },
}

/// A world at the moment in which something was done to it, and the start of the run it is from.
struct Before {
    base: Arc<Session>,
    world: Box<Session>,
}

struct Check {
    id: u64,
    rerun: Box<Rerun>,
    hashes: Vec<(u64, u64)>,
    next: usize,
}

/// Steps per slice of work: a millisecond or so at the finest resolution.
const SLICE: usize = 16;

/// Where the display is, and the copy of the world that is kept there. (See `shadow`.)
#[derive(Default)]
pub struct Shown {
    run: AtomicU64,
    step: AtomicU64,
    /// The run is hardly ahead of the display, or the display waits for it.
    close: AtomicBool,
    /// Someone needs the copy: whoever is stepping it lets go.
    wanted: AtomicU64,
    shadow: Mutex<Shadow>,
}

impl Shown {
    /// The display shows step `step` of run `run`, with hardly more recorded if `close`.
    fn set(&self, run: u64, step: u64, close: bool) {
        self.close.store(close, Relaxed);
        self.step.store(step, Relaxed);
        self.run.store(run, Release);
    }

    fn shadow(&self) -> MutexGuard<'_, Shadow> {
        self.wanted.fetch_add(1, Relaxed);
        let shadow = self.shadow.lock().unwrap();
        self.wanted.fetch_sub(1, Relaxed);
        shadow
    }

    /// Where the copy is, and where it should be.
    #[cfg(test)]
    pub fn lag(&self) -> u64 {
        let to = self.step.load(Acquire);
        to - self.shadow().step().unwrap_or(0).min(to)
    }

    /// Bring the copy a little closer. False if there is nothing to do.
    fn work(&self) -> bool {
        // (The two may be of different runs for a moment: then the copy stays put or goes less
        // far than it could. It never goes by the step of another run.)
        let run = self.run.load(Acquire);
        let step = self.step.load(Relaxed);
        let mut shadow = self.shadow.lock().unwrap();
        self.run.load(Relaxed) == run && shadow.work(run, step, self.close.load(Relaxed))
    }
}

#[derive(Default)]
pub struct Engine {
    task: Option<Task>,
    old: Option<Task>,
    /// What the last run started from, before anything was done to it.
    before: Option<Before>,
    check: Option<Check>,
    shown: Arc<Shown>,
}

impl Engine {
    fn take(&mut self, order: Order) {
        match order {
            Order::Run { id, origin, inputs } => {
                self.check = None;
                // (Edits follow each other faster than they can begin, or than the display hears
                // that they have: what the last order was to start from will do.)
                let last = match self.task.take() {
                    Some(Task::Rewind { base, session, .. }) => base.zip(Some(session)),
                    // (Large: let go of once the new run has begun.)
                    other => {
                        self.old = other;
                        None
                    }
                };
                let (session, step, base) = match origin {
                    Origin::Fresh {
                        data,
                        params,
                        setup,
                        seed,
                    } => {
                        let new = Session::new(&data, *params, &setup, seed);
                        (Box::new(new), 0, None)
                    }
                    Origin::At { base, step } => {
                        let given = self.shown.shadow().give(&base, step);
                        let before = self.before.take().map(|b| (b.base, b.world));
                        let own = [last, before].into_iter().flatten();
                        let own = own.filter(|l| Arc::ptr_eq(&l.0, &base)).map(|l| l.1);
                        let all = own.chain(given).filter(|s| s.sim.steps <= step);
                        let near = all.max_by_key(|s| s.sim.steps);
                        let near = near.unwrap_or_else(|| Box::new((*base).clone()));
                        (near, step, Some(base))
                    }
                };
                self.task = Some(Task::Rewind {
                    id,
                    from: session.sim.steps,
                    session,
                    base,
                    step,
                    inputs,
                });
            }
            Order::Check {
                id,
                data,
                log,
                hashes,
            } => {
                let last = hashes.last().map_or(0, |h| h.0);
                self.check = Some(Check {
                    id,
                    rerun: Box::new(log.rerun(&data, last)),
                    hashes,
                    next: 0,
                });
            }
            Order::Discard(x) => drop(x),
        }
    }

    fn idle(&self) -> bool {
        self.task.is_none() && self.check.is_none()
    }

    /// Do a slice of work.
    fn work(&mut self, news: &mut Vec<News>) {
        match self.task.take() {
            Some(Task::Rewind {
                id,
                mut session,
                step,
                from,
                base: start,
                inputs,
            }) => {
                for _ in 0..SLICE {
                    if session.sim.steps >= step {
                        let session_steps = session.sim.steps;
                        let old_events = session.sim.events.len();
                        // (After a shot nothing follows that fast.)
                        let fired = |i: &Input| matches!(i, Input::Fire(_));
                        // (Who has no room where they have been put is seen moving over at once,
                        // not only as time goes on.)
                        let puts = |i: &Input| !matches!(i, Input::Fire(_) | Input::SetTankData(_));
                        self.before =
                            start
                                .filter(|_| !inputs.iter().any(fired))
                                .map(|base| Before {
                                    base,
                                    world: session.clone(),
                                });
                        for i in &inputs {
                            session.input(i.clone());
                        }
                        if inputs.iter().any(puts) {
                            session.input(Input::SeatCrew);
                        }
                        let base = Arc::new((*session).clone());
                        let mut rec = Box::new(Recording::new(&session.sim));
                        let mut run = Box::new(Run::new(*session, old_events));
                        let mut batch = Batch::default();
                        run.advance(1, &mut batch);
                        rec.extend(batch);
                        self.shown.shadow().follow(id, &base);
                        let again = session_steps - from;
                        news.push(News::Started {
                            id,
                            base,
                            rec,
                            again,
                        });
                        self.continue_run(id, run, news);
                        return;
                    }
                    session.sim.step();
                }
                self.task = Some(Task::Rewind {
                    id,
                    session,
                    step,
                    from,
                    base: start,
                    inputs,
                });
            }
            Some(Task::Run { id, mut run }) => {
                self.old = None;
                let mut batch = Batch::default();
                run.advance(SLICE, &mut batch);
                if !batch.is_empty() {
                    news.push(News::More { id, batch });
                }
                // (If the copy is being stepped just now, the next time will do.)
                let close = self.shown.close.load(Relaxed);
                if let Ok(mut shadow) = self.shown.shadow.try_lock()
                    && shadow.wants(id, run.session.sim.steps, close)
                {
                    shadow.offer(&run.session);
                }
                self.continue_run(id, run, news);
            }
            None => self.work_on_check(news),
        }
    }

    fn continue_run(&mut self, id: u64, run: Box<Run>, news: &mut Vec<News>) {
        if run.done() {
            let end = Arc::new(run.session);
            news.push(News::Done { id, end });
        } else {
            self.task = Some(Task::Run { id, run });
        }
    }

    fn work_on_check(&mut self, news: &mut Vec<News>) {
        let Some(c) = self.check.as_mut() else {
            return;
        };
        let Some(&(step, hash)) = c.hashes.get(c.next) else {
            news.push(News::Checked {
                id: c.id,
                same: !c.hashes.is_empty(),
            });
            self.check = None;
            return;
        };
        let now = c.rerun.sim.steps;
        if now < step {
            c.rerun.advance((step - now).min(SLICE as u64));
            return;
        }
        // (With nothing left to run, inputs given at this very step still count.)
        c.rerun.advance(0);
        if c.rerun.sim.state_hash() == hash {
            c.next += 1;
        } else {
            let id = c.id;
            news.push(News::Checked { id, same: false });
            self.check = None;
        }
    }
}

#[cfg(feature = "native")]
mod imp {
    use super::*;
    use std::sync::Weak;
    use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

    pub struct Worker {
        orders: Mutex<Sender<Order>>,
        news: Mutex<Receiver<News>>,
        lost: bool,
        shown: Arc<Shown>,
        follower: std::thread::Thread,
    }

    impl Default for Worker {
        fn default() -> Self {
            let (orders, inbox) = channel();
            let (outbox, news) = channel();
            let engine = Engine::default();
            let shown = engine.shown.clone();
            let weak = Arc::downgrade(&shown);
            std::thread::Builder::new()
                .name("sim".into())
                .spawn(move || run(engine, inbox, outbox))
                .expect("cannot start the sim thread");
            let follower = std::thread::Builder::new()
                .name("sim shadow".into())
                .spawn(move || follow(weak))
                .expect("cannot start the sim thread");
            Worker {
                orders: Mutex::new(orders),
                news: Mutex::new(news),
                lost: false,
                shown,
                follower: follower.thread().clone(),
            }
        }
    }

    /// Keep the copy of the world at the moment on screen, until the display is gone.
    fn follow(shown: Weak<Shown>) {
        overmatch_core::share::alone();
        while let Some(shown) = shown.upgrade() {
            if shown.wanted.load(Relaxed) > 0 {
                std::thread::yield_now();
            } else if !shown.work() {
                drop(shown);
                // (Woken at every frame; now and then it looks whether it is still needed.)
                std::thread::park_timeout(std::time::Duration::from_secs(1));
            }
        }
    }

    fn run(mut engine: Engine, inbox: Receiver<Order>, outbox: Sender<News>) {
        let mut news = Vec::new();
        loop {
            if engine.idle() {
                match inbox.recv() {
                    Ok(o) => engine.take(o),
                    Err(_) => return,
                }
            }
            loop {
                match inbox.try_recv() {
                    Ok(o) => engine.take(o),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            engine.work(&mut news);
            for n in news.drain(..) {
                if outbox.send(n).is_err() {
                    return;
                }
            }
        }
    }

    impl Worker {
        pub fn send(&mut self, order: Order) {
            // (If the thread is gone, `pump` says so.)
            let _ = self.orders.get_mut().unwrap().send(order);
        }

        #[cfg(test)]
        pub fn shown(&self) -> &Shown {
            &self.shown
        }

        /// The display shows step `step` of run `run`, with hardly more recorded if `close`.
        pub fn show(&mut self, run: u64, step: u64, close: bool) {
            self.shown.set(run, step, close);
            self.follower.unpark();
        }

        /// What has come out since the last call.
        pub fn pump(&mut self, _budget_s: f64) -> Vec<News> {
            let rx = self.news.get_mut().unwrap();
            let mut out = Vec::new();
            loop {
                match rx.try_recv() {
                    Ok(n) => out.push(n),
                    Err(TryRecvError::Empty) => return out,
                    Err(TryRecvError::Disconnected) => {
                        if !std::mem::replace(&mut self.lost, true) {
                            bevy::log::error!("the sim thread has stopped (it panicked)");
                        }
                        return out;
                    }
                }
            }
        }
    }
}

#[cfg(not(feature = "native"))]
mod imp {
    use super::*;
    use bevy::platform::time::Instant;

    #[derive(Default)]
    pub struct Worker {
        engine: Engine,
    }

    impl Worker {
        pub fn send(&mut self, order: Order) {
            self.engine.take(order);
        }

        /// The display shows step `step` of run `run`, with hardly more recorded if `close`.
        pub fn show(&mut self, run: u64, step: u64, close: bool) {
            self.engine.shown.set(run, step, close);
        }

        /// Work for about `budget_s` and return what came out.
        pub fn pump(&mut self, budget_s: f64) -> Vec<News> {
            let start = Instant::now();
            let mut out = Vec::new();
            let shown = self.engine.shown.clone();
            loop {
                let busy = !self.engine.idle();
                if !(busy | shown.work()) || start.elapsed().as_secs_f64() >= budget_s {
                    break;
                }
                self.engine.work(&mut out);
            }
            out
        }
    }
}

pub use imp::Worker;
