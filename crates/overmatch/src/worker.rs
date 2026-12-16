//! Runs the sim ahead of the display: on its own thread on native builds, in slices between
//! frames otherwise. It takes orders and reports what comes out; the order of steps and
//! inputs is fixed by the order itself, never by timing.

use overmatch_core::recording::{Batch, Recording, Run};
use overmatch_core::session::Rerun;
use overmatch_core::{GameData, Input, InputLog, RangeSetup, Session, SimParams};
use std::any::Any;
use std::sync::Arc;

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
        inputs: Vec<Input>,
    },
    Run {
        id: u64,
        run: Box<Run>,
    },
}

struct Check {
    id: u64,
    rerun: Box<Rerun>,
    hashes: Vec<(u64, u64)>,
    next: usize,
}

/// Steps per slice of work: a millisecond or so at the finest resolution.
const SLICE: usize = 16;

#[derive(Default)]
pub struct Engine {
    task: Option<Task>,
    check: Option<Check>,
}

impl Engine {
    fn take(&mut self, order: Order) {
        match order {
            Order::Run { id, origin, inputs } => {
                self.check = None;
                let (session, step) = match origin {
                    Origin::Fresh {
                        data,
                        params,
                        setup,
                        seed,
                    } => (Session::new(&data, *params, &setup, seed), 0),
                    Origin::At { base, step } => ((*base).clone(), step),
                };
                self.task = Some(Task::Rewind {
                    id,
                    session: Box::new(session),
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
                inputs,
            }) => {
                for _ in 0..SLICE {
                    if session.sim.steps >= step {
                        let old_events = session.sim.events.len();
                        for i in &inputs {
                            session.input(i.clone());
                        }
                        let base = Arc::new((*session).clone());
                        let mut rec = Box::new(Recording::new(&session.sim));
                        let mut run = Box::new(Run::new(*session, old_events));
                        let mut batch = Batch::default();
                        run.advance(1, &mut batch);
                        rec.extend(batch);
                        news.push(News::Started { id, base, rec });
                        self.continue_run(id, run, news);
                        return;
                    }
                    session.sim.step();
                }
                self.task = Some(Task::Rewind {
                    id,
                    session,
                    step,
                    inputs,
                });
            }
            Some(Task::Run { id, mut run }) => {
                let mut batch = Batch::default();
                run.advance(SLICE, &mut batch);
                if !batch.is_empty() {
                    news.push(News::More { id, batch });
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
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

    pub struct Worker {
        orders: Mutex<Sender<Order>>,
        news: Mutex<Receiver<News>>,
        lost: bool,
    }

    impl Default for Worker {
        fn default() -> Self {
            let (orders, inbox) = channel();
            let (outbox, news) = channel();
            std::thread::Builder::new()
                .name("sim".into())
                .spawn(move || run(inbox, outbox))
                .expect("cannot start the sim thread");
            Worker {
                orders: Mutex::new(orders),
                news: Mutex::new(news),
                lost: false,
            }
        }
    }

    fn run(inbox: Receiver<Order>, outbox: Sender<News>) {
        let mut engine = Engine::default();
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

        /// Work for about `budget_s` and return what came out.
        pub fn pump(&mut self, budget_s: f64) -> Vec<News> {
            let start = Instant::now();
            let mut out = Vec::new();
            while !self.engine.idle() && start.elapsed().as_secs_f64() < budget_s {
                self.engine.work(&mut out);
            }
            out
        }
    }
}

pub use imp::Worker;
