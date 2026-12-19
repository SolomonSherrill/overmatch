//! What is on screen: the recording of the current run, where playback stands in it, and
//! replays. The sim itself runs ahead in the worker; the display only ever reads frames that
//! are already there, at a steady pace.

use crate::worker::{News, Order, Origin, Worker};
use bevy::prelude::*;
use overmatch_core::recording::{Frame, Motion, Recording, Scene};
use overmatch_core::{
    EventKind, GameData, Input, InputLog, RangeSetup, Session, ShotReport, SimEvent, SimParams,
};
use std::sync::Arc;

/// Wall-clock time the sim may take from a frame where it has no thread of its own, s.
const SIM_BUDGET_S: f64 = 0.0065;
/// With less than this recorded ahead of the display the run gets all the machine has, s.
const CLOSE_S: f64 = 0.1;
/// A replay starts this long before contact, s.
const BEFORE_CONTACT_S: f64 = 120e-6;

/// A run of the sim: its recording, and what it takes to run it again.
pub struct Take {
    pub id: u64,
    /// It began with an untouched range.
    pub fresh: bool,
    pub rec: Recording,
    data: Arc<GameData>,
    log: InputLog,
    /// All of it is recorded.
    pub complete: bool,
    /// The re-simulation from seed + inputs came out the same (full state), or not.
    pub verified: Option<bool>,
}

impl Take {
    /// The last shot fired in it, as the sim was given it.
    #[cfg(test)]
    pub fn fired(&self) -> Option<&overmatch_core::FireCommand> {
        self.log.inputs.iter().rev().find_map(|(_, i)| match i {
            Input::Fire(cmd) => Some(cmd),
            _ => None,
        })
    }

    fn event_s(&self, is: impl Fn(&EventKind) -> bool) -> Option<f64> {
        let n = self.rec.events.iter().position(|e| is(&e.kind))?;
        let f = self.rec.frames.get(self.rec.frame_of_event(n))?;
        Some(f.screen_s)
    }

    /// Display time of the first frame at or after sim time `t`.
    fn screen_at(&self, t: f64) -> f64 {
        let frames = &self.rec.frames;
        let n = frames.partition_point(|f| f.time < t);
        frames.get(n).or(frames.last()).map_or(0.0, |f| f.screen_s)
    }

    pub fn is_shot(&self) -> bool {
        self.event_s(|k| matches!(k, EventKind::Fired { .. }))
            .is_some()
    }

    pub fn decided_s(&self) -> Option<f64> {
        self.event_s(|k| matches!(k, EventKind::Outcome { .. }))
    }

    fn contact(&self) -> Option<&SimEvent> {
        let hit = |e: &&SimEvent| matches!(e.kind, EventKind::Impact { .. });
        self.rec.events.iter().find(hit)
    }

    /// The part worth watching: just before contact until everything lies still (as far as
    /// it is recorded).
    pub fn span(&self) -> (f64, f64) {
        let from = self
            .contact()
            .map_or(0.0, |e| self.screen_at(e.time - BEFORE_CONTACT_S));
        let end = self.rec.frames.last().map_or(0.0, |f| f.screen_s);
        let to = self.settled_s().unwrap_or(end);
        (from, to.max(from))
    }

    /// What happened when (display time), for the timeline: the first of each kind.
    pub fn marks(&self) -> Vec<(f64, &'static str)> {
        let mut out: Vec<(f64, &'static str)> = Vec::new();
        for (n, e) in self.rec.events.iter().enumerate() {
            let name = match e.kind {
                EventKind::Impact { .. } => "impact",
                EventKind::Perforation { .. } => "perforated",
                EventKind::Ricochet { .. } => "ricochet",
                EventKind::Embedded { .. } => "stopped",
                EventKind::SpallBurst { .. } => "spall",
                EventKind::Plug { .. } => "plug free",
                EventKind::CookOff { .. } => "ammo cook-off",
                EventKind::Explosion { .. } => "explosion",
                _ => continue,
            };
            if out.iter().all(|o| o.1 != name)
                && let Some(f) = self.rec.frames.get(self.rec.frame_of_event(n))
            {
                out.push((f.screen_s, name));
            }
        }
        out.extend(self.settled_s().map(|s| (s, "settled")));
        out
    }

    /// When the dust has settled, if that is recorded: every piece at rest or out of the slice
    /// and nothing burning any more, or `MOST_S` of sim time after the start, whichever comes
    /// first (so a level never hangs on a fire). Display time.
    pub fn dust_s(&self) -> Option<f64> {
        let frames = &self.rec.frames;
        let t0 = frames.first()?.time;
        let cap = frames.partition_point(|f| f.time - t0 < overmatch_core::attack::MOST_S);
        let busy = |f: &Frame| f.burning() || !matches!(f.motion, Motion::Cooling | Motion::Idle);
        let Some(n) = frames[..cap].iter().rposition(busy) else {
            return Some(frames[0].screen_s);
        };
        if let Some(f) = frames.get(cap).filter(|_| n + 1 == cap) {
            // (Still busy at the cap.)
            return Some(f.screen_s);
        }
        // (A recording that ends while something still moves or burns ends there.)
        let f = frames
            .get(n + 1)
            .or(frames.last().filter(|_| self.complete))?;
        (self.complete || frames.len() > n + 60).then_some(f.screen_s)
    }

    /// When the last piece came to rest, if that is recorded.
    pub fn settled_s(&self) -> Option<f64> {
        let frames = &self.rec.frames;
        let moving = |f: &Frame| !matches!(f.motion, Motion::Cooling | Motion::Idle);
        let n = frames.iter().rposition(moving)?;
        let f = frames.get(n + 1)?;
        // (While it is still running, something may start moving again.)
        (self.complete || frames.len() > n + 60).then_some(f.screen_s)
    }
}

/// Playback of something that has been shown before.
pub struct Replay {
    /// Of the last shot, when the range has been edited since.
    pub past: bool,
    pub at: f64,
    pub to: f64,
    /// Where the impact camera looks while the shell is under way; none when scrubbing the
    /// timeline.
    pub focus: Option<Vec2>,
    /// Held by the mouse.
    pub held: bool,
    seen: usize,
}

/// How far the recording has been ahead of the display during this run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lead {
    /// Smallest lead since first contact, s of display time at 1x.
    pub least_s: Option<f64>,
    /// Times the display caught up and had to wait, and for how long in all.
    pub stalls: u32,
    pub stalled_s: f64,
    stalling: bool,
}

struct Waiting {
    id: u64,
    origin: Origin,
    inputs: Vec<Input>,
}

#[derive(Resource)]
pub struct Player {
    worker: Worker,
    data: Arc<GameData>,
    /// The tanks in `data` are not those the current run was started with.
    new_tanks: bool,
    next_id: u64,
    /// An ordered run whose first frame is not here yet.
    waiting: Option<Waiting>,
    run_id: u64,
    check_id: u64,
    want_check: bool,
    /// The world at the start of the current run, and at its end once that is reached.
    base: Option<Arc<Session>>,
    /// Steps the current run had to take again before it could begin.
    again: u64,
    /// How long the display has been waiting for an ordered run, s.
    pub waited_s: f64,
    end: Option<Arc<Session>>,
    pub take: Option<Take>,
    /// The last shot, if the current run is not one.
    pub past: Option<Take>,
    pub scene: Scene,
    scene_past: bool,
    /// Where live playback stands, s of display time at 1x.
    pub live: f64,
    seen: usize,
    pub replay: Option<Replay>,
    /// Events that have just been shown.
    pub news: Vec<SimEvent>,
    pub lead: Lead,
    /// Display time the last frame asked for and got, live (not in a replay), s at 1x: less is got
    /// when the sim has not got that far yet.
    pub progress: (f64, f64),
    /// Leads and stalls of finished runs, for the log.
    pub total_stalls: u32,
    pub total_stalled_s: f64,
    /// Set when a replay check comes back.
    pub checked: Option<bool>,
    /// Set when a run begins: where everyone is then.
    pub seated: Option<Vec<overmatch_core::DummySpec>>,
}

/// What moves playback on in one frame.
#[derive(Clone, Copy)]
pub struct Tick {
    /// Seconds since the last frame.
    pub dt: f64,
    /// Display speed (1, 0.25, ...); 0 when paused.
    pub speed: f64,
    /// Go to the next recorded frame.
    pub step: bool,
}

impl Player {
    pub fn new(data: &GameData) -> Self {
        Player {
            worker: Worker::default(),
            data: Arc::new(data.clone()),
            new_tanks: false,
            next_id: 0,
            waiting: None,
            run_id: 0,
            check_id: 0,
            want_check: false,
            base: None,
            again: 0,
            waited_s: 0.0,
            end: None,
            take: None,
            past: None,
            scene: Scene::default(),
            scene_past: false,
            live: 0.0,
            seen: 0,
            replay: None,
            news: Vec::new(),
            lead: Lead::default(),
            progress: (0.0, 0.0),
            total_stalls: 0,
            total_stalled_s: 0.0,
            checked: None,
            seated: None,
        }
    }

    pub fn set_data(&mut self, data: &GameData) {
        self.data = Arc::new(data.clone());
        if let Some(t) = self.past.take() {
            self.worker.send(Order::Discard(Box::new(t)));
        }
    }

    /// The same data but for tanks that do not stand on the range: the world goes on as it is,
    /// and the last shot can still be replayed.
    pub fn set_spare_tanks(&mut self, data: &GameData) {
        self.data = Arc::new(data.clone());
        self.new_tanks = true;
    }

    /// Start over with an untouched range.
    pub fn fresh(&mut self, setup: &RangeSetup, params: &SimParams, seed: u64, inputs: Vec<Input>) {
        let origin = Origin::Fresh {
            data: self.data.clone(),
            params: Box::new(params.clone()),
            setup: setup.clone(),
            seed,
        };
        self.new_tanks = false;
        self.order(origin, inputs);
    }

    /// Do something to the world as it is on screen (or was, before the replay that is
    /// running).
    pub fn input(&mut self, input: Input) {
        if self.new_tanks && matches!(input, Input::SetTank { spec: Some(_), .. }) {
            self.new_tanks = false;
            self.input(Input::SetTankData(self.data.tanks.clone()));
        }
        if let Some(w) = self.waiting.take() {
            // Not begun yet: one more thing to do at its start. Edits of the same thing
            // replace each other, so dragging a slider does not pile them up.
            let mut inputs = w.inputs;
            let same = |a: &Input| match (a, &input) {
                (
                    Input::SetPlate {
                        index: a,
                        spec: Some(_),
                    },
                    Input::SetPlate {
                        index: b,
                        spec: Some(_),
                    },
                )
                | (
                    Input::SetDummy {
                        index: a,
                        spec: Some(_),
                    },
                    Input::SetDummy {
                        index: b,
                        spec: Some(_),
                    },
                )
                | (Input::MoveDummy { index: a, .. }, Input::MoveDummy { index: b, .. }) => a == b,
                _ => false,
            };
            match inputs.last_mut() {
                Some(last) if same(last) => *last = input,
                _ => inputs.push(input),
            }
            self.order(w.origin, inputs);
            return;
        }
        let (Some(take), Some(base)) = (&self.take, &self.base) else {
            return;
        };
        let (frame, _) = take.rec.frame_at(self.live);
        let at_end = frame + 1 >= take.rec.frames.len();
        let origin = match &self.end {
            Some(end) if at_end => Origin::At {
                base: end.clone(),
                step: end.sim.steps,
            },
            _ => Origin::At {
                base: base.clone(),
                step: take.rec.frames[frame].step,
            },
        };
        self.order(origin, vec![input]);
    }

    fn order(&mut self, origin: Origin, inputs: Vec<Input>) {
        self.next_id += 1;
        let id = self.next_id;
        self.worker.send(Order::Run {
            id,
            origin: origin.clone(),
            inputs: inputs.clone(),
        });
        self.waiting = Some(Waiting { id, origin, inputs });
        self.replay = None;
        self.want_check = false;
    }

    /// The take on screen.
    pub fn shown(&self) -> Option<&Take> {
        match &self.replay {
            Some(r) if r.past => self.past.as_ref(),
            _ => self.take.as_ref(),
        }
    }

    /// Display time of what is on screen, in the take that is shown.
    pub fn at(&self) -> f64 {
        self.replay.as_ref().map_or(self.live, |r| r.at)
    }

    /// Which picture is on screen: the scene (another player's runs are numbered from the same
    /// start), the run, whether it is the shot before it, and the frame.
    pub fn picture(&self) -> (u64, u64, bool, usize) {
        let past = self.replay.as_ref().is_some_and(|r| r.past);
        let frame = self.shown().map_or(0, |t| t.rec.frame_at(self.at()).0);
        let run = self.shown().map_or(0, |t| t.id);
        (self.scene.generation(), run, past, frame)
    }

    pub fn frame(&self) -> Option<&Frame> {
        let t = self.shown()?;
        t.rec.frames.get(t.rec.frame_at(self.at()).0)
    }

    /// Where the impact camera looks now.
    pub fn focus(&self) -> Option<Vec2> {
        let place = self.replay.as_ref()?.focus?;
        self.frame()?.slow.then_some(place)
    }

    pub fn report(&self) -> Option<&ShotReport> {
        self.frame().map(|f| &*f.report)
    }

    /// Recorded display time ahead of what is shown, s.
    pub fn ahead_s(&self) -> f64 {
        let end = |t: &Take| t.rec.frames.last().map_or(0.0, |f| f.screen_s);
        self.take.as_ref().map_or(0.0, end) - self.live
    }

    /// There is a world to fire at, and nothing that was ordered is still to come.
    pub fn ready(&self) -> bool {
        self.take.is_some() && self.waiting.is_none()
    }

    /// Sim time since the last shot was fired, if nothing has been done to the range after it, s.
    pub fn shot_age_s(&self) -> Option<f64> {
        let t = self.take.as_ref().filter(|t| t.is_shot())?;
        let now = t.rec.frames.get(t.rec.frame_at(self.live).0)?;
        Some(now.time - t.rec.frames[0].time)
    }

    pub fn data(&self) -> Arc<GameData> {
        self.data.clone()
    }

    /// The world after the last run, once all that is still to be shown of it is things cooling
    /// down.
    pub fn at_rest(&self) -> Option<Arc<Session>> {
        let end = self.end.as_ref().filter(|_| self.waiting.is_none())?;
        let frames = &self.take.as_ref()?.rec.frames;
        let still = |f: &Frame| matches!(f.motion, Motion::Cooling | Motion::Idle);
        let from = self.take.as_ref()?.rec.frame_at(self.live).0;
        frames[from..].iter().all(still).then(|| end.clone())
    }

    /// The sim is still running.
    /// Steps the last run took, and the hash of its full state at its end.
    #[cfg(test)]
    pub fn end_state(&self) -> Option<(u64, u64)> {
        let s = &self.end.as_ref()?.sim;
        Some((s.steps, s.state_hash()))
    }

    pub fn computing(&self) -> bool {
        self.waiting.is_some() || self.end.is_none()
    }

    /// What was asked for last has not begun yet.
    pub fn starting(&self) -> bool {
        self.waiting.is_some()
    }

    /// The last shot whose outcome has been shown.
    fn replayable(&self) -> Option<bool> {
        let current = self.take.as_ref().filter(|t| t.is_shot());
        match current {
            Some(t) => t
                .decided_s()
                .is_some_and(|d| d <= self.live)
                .then_some(false),
            None => self.past.as_ref().map(|_| true),
        }
    }

    /// A shot is playing: from the moment it is fired (even before it has begun) until all it set
    /// moving has come to rest on screen, and while a replay runs. The aim marker is hidden then
    /// and works nothing out, and the prediction waits.
    pub fn playing_shot(&self) -> bool {
        let fire = |i: &Input| matches!(i, Input::Fire(_));
        let fired = self
            .waiting
            .as_ref()
            .is_some_and(|w| w.inputs.iter().any(fire));
        let shot = self.take.as_ref().filter(|t| t.is_shot());
        let moving = shot.is_some_and(|t| t.settled_s().is_none_or(|s| self.live < s));
        fired || moving || self.replay.is_some()
    }

    /// The shot on screen has hit something by the moment shown (its first impact frame).
    pub fn past_hit(&self) -> bool {
        let Some(t) = self.shown().filter(|t| t.is_shot()) else {
            return false;
        };
        let now = t.rec.frame_at(self.at()).0;
        (t.rec.frames.iter().take(now + 1)).any(|f| f.motion == Motion::Impact)
    }

    /// The dust of the last shot has settled on screen (see `Take::dust_s`): true too when the
    /// run on screen is no shot.
    pub fn dust_settled(&self) -> bool {
        match self.take.as_ref().filter(|t| t.is_shot()) {
            Some(t) => t.dust_s().is_some_and(|s| self.live >= s),
            None => true,
        }
    }

    pub fn has_shot(&self) -> bool {
        self.past.is_some() || self.take.as_ref().is_some_and(|t| t.is_shot())
    }

    /// Play the last shot again, at the pace it had, as far as it has been shown; and have it
    /// simulated again from seed and inputs to see that it comes out the same. False if no
    /// outcome has been shown yet.
    pub fn start_replay(&mut self) -> bool {
        let Some(past) = self.replayable() else {
            return false;
        };
        let t = if past { &self.past } else { &self.take };
        let t = t.as_ref().expect("replayable");
        let (from, end) = t.span();
        self.replay = Some(Replay {
            past,
            at: from,
            to: if past { end } else { end.min(self.live) },
            focus: t
                .contact()
                .map(|e| Vec2::new(e.pos.x as f32, e.pos.y as f32)),
            held: false,
            seen: t.rec.frames[t.rec.frame_at(from).0].events,
        });
        self.want_check = t.verified.is_none();
        true
    }

    /// Show the current shot at a point of its timeline. Nothing happens before there is
    /// something to see.
    pub fn scrub(&mut self, to: f64, held: bool) {
        let Some(t) = self.shown() else { return };
        if !t.is_shot() {
            return;
        }
        let (from, end) = t.span();
        let past = self.replay.as_ref().is_some_and(|r| r.past);
        // Only what has been seen live can be seen again.
        let end = if past { end } else { end.min(self.live) };
        let at = to.clamp(from.min(end), end);
        let seen = t.rec.frames[t.rec.frame_at(at).0].events;
        let r = self.replay.get_or_insert(Replay {
            past: false,
            at,
            to: end,
            focus: None,
            held,
            seen,
        });
        r.to = r.to.max(end);
        (r.at, r.held, r.seen) = (at, held, seen);
    }

    pub fn stop_replay(&mut self) {
        self.replay = None;
    }

    /// Live playback of a fired shell's flight jumps ahead to just before its first contact,
    /// where the display has begun to slow down by itself (the cinematic shot hands over there).
    /// Only forward, only to what has been recorded, never in a replay. Whether it jumped.
    pub fn skip_flight(&mut self) -> bool {
        if self.replay.is_some() {
            return false;
        }
        let Some(t) = &self.take else { return false };
        if !t.is_shot() {
            return false;
        }
        let live = self.live;
        let ahead = t.rec.frames.iter().filter(|f| f.screen_s > live);
        let slow =
            |f: &&Frame| f.rate < overmatch_core::recording::FLIGHT || f.motion == Motion::Impact;
        let Some(to) = ahead.clone().find(slow).map(|f| f.screen_s) else {
            return false;
        };
        self.live = to;
        self.lay_out();
        true
    }

    fn receive(&mut self) {
        for n in self.worker.pump(SIM_BUDGET_S) {
            match n {
                News::Started {
                    id,
                    base,
                    rec,
                    again,
                } => {
                    if self.waiting.as_ref().is_none_or(|w| w.id != id) {
                        self.worker.send(Order::Discard(Box::new((base, rec))));
                        continue;
                    }
                    let from = self.waiting.take().map(|w| w.origin);
                    // The data its log starts with: that of the run it goes on from.
                    let data = match (&from, &self.take) {
                        (Some(Origin::Fresh { data, .. }), _) => data.clone(),
                        (_, Some(t)) => t.data.clone(),
                        _ => self.data.clone(),
                    };
                    self.run_id = id;
                    self.again = again;
                    let take = Take {
                        id,
                        fresh: matches!(from, Some(Origin::Fresh { .. })),
                        rec: *rec,
                        data,
                        log: base.log.clone(),
                        complete: false,
                        verified: None,
                    };
                    let shot = take.is_shot();
                    let crew = base.sim.crew.dummies.iter();
                    self.seated = Some(crew.map(|d| d.spec.clone()).collect());
                    let old = self.take.replace(take);
                    let old_base = self.base.replace(base);
                    let old_end = self.end.take();
                    let mut junk = None;
                    if shot {
                        junk = self.past.take();
                    }
                    let junk2 = match old {
                        Some(t) if !shot && t.is_shot() && t.complete => self.past.replace(t),
                        t => t,
                    };
                    self.worker
                        .send(Order::Discard(Box::new((junk, junk2, old_base, old_end))));
                    self.total_stalls += self.lead.stalls;
                    self.total_stalled_s += self.lead.stalled_s;
                    self.lead = Lead::default();
                    self.replay = None;
                    self.live = 0.0;
                    self.seen = 0;
                    self.scene_past = false;
                    self.scene.switch(&self.take.as_ref().unwrap().rec);
                }
                News::More { id, batch } if id == self.run_id => {
                    if let Some(t) = &mut self.take {
                        t.rec.extend(batch);
                    }
                }
                News::Done { id, end } if id == self.run_id => {
                    if let Some(t) = &mut self.take {
                        t.complete = true;
                    }
                    self.end = Some(end);
                }
                News::Checked { id, same } if id == self.check_id => {
                    self.check_id = 0;
                    self.checked = Some(same);
                    for t in [&mut self.take, &mut self.past].into_iter().flatten() {
                        if t.is_shot() {
                            t.verified = Some(same);
                        }
                    }
                }
                _ => {}
            }
        }
        if self.want_check && self.waiting.is_none() {
            self.send_check();
        }
    }

    fn send_check(&mut self) {
        let past = self.replay.as_ref().is_some_and(|r| r.past);
        let t = if past { &self.past } else { &self.take };
        let Some(t) = t.as_ref().filter(|t| t.complete && t.is_shot()) else {
            return;
        };
        self.want_check = false;
        self.next_id += 1;
        self.check_id = self.next_id;
        self.worker.send(Order::Check {
            id: self.check_id,
            data: t.data.clone(),
            log: t.log.clone(),
            hashes: t.rec.hashes.clone(),
        });
    }

    /// Move on by one display frame and lay out what is to be drawn.
    pub fn advance(&mut self, tick: Tick) {
        self.news.clear();
        self.progress = (0.0, 0.0);
        self.receive();
        // A run that has been ordered but not begun: hold the picture (a few ms; longer
        // only when a world in motion has to be brought to the moment of the input).
        if self.waiting.is_some() {
            self.waited_s += tick.dt;
            return;
        }
        self.waited_s = 0.0;
        let Some(take) = &self.take else { return };
        if let Some(r) = &mut self.replay {
            let t = match r.past {
                true => self.past.as_ref(),
                false => Some(take),
            };
            let Some(t) = t else { return };
            if tick.step {
                r.at = next_frame(&t.rec, r.at);
            } else if !r.held {
                r.at += tick.dt * tick.speed;
            }
            let frame = t.rec.frame_at(r.at).0;
            let events = t.rec.frames[frame].events;
            self.news
                .extend_from_slice(&t.rec.events[r.seen.min(events)..events]);
            r.seen = events;
            if r.at >= r.to && !r.held {
                self.replay = None;
            }
        } else {
            let frames = &take.rec.frames;
            let end = frames.last().map_or(0.0, |f| f.screen_s);
            if tick.step {
                self.live = next_frame(&take.rec, self.live);
            } else {
                self.live += tick.dt * tick.speed;
            }
            let short = self.live > end && !take.complete && tick.speed > 0.0;
            if !tick.step {
                let wanted = tick.dt * tick.speed;
                self.progress = (wanted, wanted - (self.live - end).max(0.0));
            }
            if short {
                self.lead.stalled_s += (self.live - end) / tick.speed;
                self.lead.stalls += !self.lead.stalling as u32;
            }
            self.lead.stalling = short;
            self.live = self.live.min(end);
            let frame = &frames[take.rec.frame_at(self.live).0];
            if frame.motion == Motion::Impact && !take.complete {
                let ahead = end - self.live;
                let least = self.lead.least_s.get_or_insert(ahead);
                *least = least.min(ahead);
            }
            let events = frame.events;
            self.news
                .extend_from_slice(&take.rec.events[self.seen.min(events)..events]);
            self.seen = events;
        }
        if let Some(t) = &self.take {
            let frame = t.rec.frame_at(self.live).0;
            let close = !t.complete && self.ahead_s() < CLOSE_S;
            self.worker
                .show(self.run_id, t.rec.frames[frame].step, close);
        }
        self.lay_out();
    }

    fn lay_out(&mut self) {
        let past = self.replay.as_ref().is_some_and(|r| r.past);
        let at = self.at();
        let t = if past { &self.past } else { &self.take };
        let Some(t) = t else { return };
        if past != self.scene_past {
            self.scene.switch(&t.rec);
            self.scene_past = past;
        }
        let (frame, part) = t.rec.frame_at(at);
        self.scene.show(&t.rec, frame, part);
    }
}

fn next_frame(rec: &Recording, at: f64) -> f64 {
    let n = rec.frame_at(at).0 + 1;
    let f = rec.frames.get(n).or(rec.frames.last());
    f.map_or(0.0, |f| f.screen_s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Range;
    use overmatch_core::setup::Fire;
    use overmatch_core::{Facing, Resolution, SavedSetup, V2};

    const TICK: Tick = Tick {
        dt: 1.0 / 120.0,
        speed: 1.0,
        step: false,
    };

    fn range(cell_mm: f32) -> (Range, Player) {
        let mut r = Range::new(GameData::embedded());
        let mut p = Player::new(&r.data);
        r.setup.resolution = Resolution { cell_mm };
        r.rebuild(&mut p);
        (r, p)
    }

    /// Let the sim finish, with the display standing still.
    fn finish(p: &mut Player) {
        while p.computing() {
            p.advance(Tick { speed: 0.0, ..TICK });
        }
    }

    /// Play at full speed until `until`.
    fn play(p: &mut Player, until: impl Fn(&Player) -> bool) {
        while !until(p) {
            p.advance(TICK);
        }
    }

    fn end_hash(p: &Player) -> (u64, u64) {
        let s = &p.end.as_ref().unwrap().sim;
        (s.steps, s.state_hash())
    }

    fn rerun_hash(p: &Player, data: &GameData) -> u64 {
        let end = p.end.as_ref().unwrap();
        let mut again = end.log.rerun(data, end.sim.steps);
        while !again.advance(1000) {}
        again.sim.state_hash()
    }

    /// A setup saved from the range, loaded and run headless, is the shot the game fires.
    #[test]
    fn a_saved_setup_is_the_shot_the_range_fires() {
        let (mut r, mut p) = range(4.0);
        let saved = SavedSetup {
            name: "range".into(),
            range: r.setup.clone(),
            shell: r.shell().id.clone(),
            fire: Fire::Gun(r.gun.clone()),
            seed: r.seed,
        };
        r.fire(&mut p, 0.0).unwrap();
        finish(&mut p);
        let (steps, hash) = end_hash(&p);
        let mut headless = SavedSetup::from_ron(&saved.to_ron())
            .unwrap()
            .start(&r.data, r.params.clone())
            .unwrap();
        while headless.steps < steps {
            headless.step();
        }
        assert!(headless.report.first_contact_s.is_some());
        assert_eq!(hash, headless.state_hash());
    }

    /// A replay is checked against a run from seed + inputs, also when damage stayed from
    /// earlier shots and the range was edited in between, and one fired before the last
    /// had settled.
    #[test]
    fn replays_are_re_simulated_and_identical() {
        let (mut r, mut p) = range(4.0);
        r.persist_damage = true;
        r.fire(&mut p, 0.0).unwrap();
        play(&mut p, |p| p.report().is_some_and(|r| r.outcome.is_some()));
        r.setup.plates[0].thickness_mm = 60.0;
        r.edit_plate(0, &mut p);
        finish(&mut p);
        assert!(p.past.is_none() || p.past.as_ref().unwrap().is_shot());
        r.fire(&mut p, 0.0).unwrap();
        play(&mut p, |p| p.start_replay_ready());
        assert!(p.start_replay());
        play(&mut p, |p| p.checked.is_some());
        assert_eq!(p.checked, Some(true));
        finish(&mut p);
        assert_eq!(end_hash(&p).1, rerun_hash(&p, &r.data));
        // A log that says something else is caught.
        let t = p.take.as_mut().unwrap();
        t.log.seed += 1;
        t.verified = None;
        p.checked = None;
        assert!(p.start_replay());
        play(&mut p, |p| p.checked.is_some());
        assert_eq!(p.checked, Some(false));
    }

    impl Player {
        fn start_replay_ready(&self) -> bool {
            self.waiting.is_none() && self.replayable() == Some(false)
        }
    }

    /// What is done to the range is done to what is on screen, not to what the sim has run
    /// ahead to.
    #[test]
    fn inputs_apply_to_what_is_shown() {
        let (mut r, mut p) = range(4.0);
        r.persist_damage = true;
        r.fire(&mut p, 0.0).unwrap();
        finish(&mut p);
        // The sim is done; the display is only at first contact.
        play(&mut p, |p| {
            p.report().is_some_and(|r| r.first_contact_s.is_some())
        });
        let shown = p.frame().unwrap().step;
        assert!(shown < end_hash(&p).0);
        r.fire(&mut p, 0.0).unwrap();
        finish(&mut p);
        let at = p.end.as_ref().unwrap().log.inputs.iter().map(|i| i.0);
        assert_eq!(at.collect::<Vec<_>>(), [0, shown]);
        assert_eq!(end_hash(&p).1, rerun_hash(&p, &r.data));
    }

    /// Also when a tank that stood on the range at its start has been changed since.
    #[test]
    fn a_replay_knows_the_tanks_there_were() {
        let (mut r, mut p) = range(4.0);
        r.persist_damage = true;
        let mut data = r.data.clone();
        let mut mine = data.tank("ft").unwrap().clone();
        mine.id = "mine".into();
        data.tanks.push(mine);
        r.set_data(data.clone(), &mut p);
        play(&mut p, |p| !p.computing());
        let at = V2::new(6000.0, 1000.0);
        r.add_tank("mine", Facing::Front, at, &mut p).unwrap();
        play(&mut p, |p| !p.computing());
        r.remove_tank(0, &mut p);
        play(&mut p, |p| !p.computing());
        data.tanks.last_mut().unwrap().front.armor.remove(0);
        r.renew_tanks(data, &["mine".into()], &mut p);
        r.fire(&mut p, 0.0).unwrap();
        play(&mut p, |p| !p.computing() && p.frame().is_some());
        while !p.start_replay() {
            p.advance(Tick {
                dt: 0.05,
                speed: 1.0,
                step: false,
            });
        }
        play(&mut p, |p| p.checked.is_some());
        assert_eq!(p.checked, Some(true));
    }

    /// A replay runs at the pace of the shot itself, and goes on until it is back where the live
    /// picture stands.
    #[test]
    fn a_replay_keeps_the_pace_of_the_shot() {
        let (mut r, mut p) = range(4.0);
        r.fire(&mut p, 0.0).unwrap();
        finish(&mut p);
        // (Display time and sim time in each tick, from contact on.)
        let pace = |p: &mut Player, to: f64| {
            let mut seen = Vec::new();
            while p.at() < to && seen.len() < 20_000 {
                p.advance(TICK);
                seen.push((p.at(), p.scene.time, p.focus().is_some()));
            }
            seen
        };
        let (from, end) = p.take.as_ref().unwrap().span();
        play(&mut p, |p| p.live >= from);
        let live = pace(&mut p, end);
        assert!(p.start_replay());
        let again = pace(&mut p, end);
        // (Sim time at display time `at`, between the ticks around it: the live picture's ticks
        // and the replay's need not fall on the same display times.)
        let time_at = |seen: &[(f64, f64, bool)], at: f64| {
            let n = seen.partition_point(|s| s.0 < at).clamp(1, seen.len() - 1);
            let (a, b) = (seen[n - 1], seen[n]);
            let k = ((at - a.0) / (b.0 - a.0).max(1e-12)).clamp(0.0, 1.0);
            a.1 + k * (b.1 - a.1)
        };
        let ticks = (end - from) / (TICK.dt * TICK.speed);
        assert!(
            (again.len() as f64 - ticks).abs() < 5.0,
            "{} ticks",
            again.len()
        );
        assert_eq!(live.last().unwrap().1, again.last().unwrap().1);
        for part in [0.1, 0.4, 0.8] {
            let at = from + part * (end - from);
            let (a, b) = (time_at(&live, at), time_at(&again, at));
            assert!(
                (a - b).abs() <= 0.2 * TICK.dt * TICK.speed * 2.0,
                "{a} and {b}"
            );
        }
        // The camera is close to the impact while the shell is under way, and then no more.
        let close = again.iter().filter(|s| s.2).count();
        assert!(close > 0 && again[..close].iter().all(|s| s.2));
        assert!(close < again.len());
        p.advance(TICK);
        assert!(p.replay.is_none());
    }

    /// Scrubbing moves only the picture.
    #[test]
    fn scrubbing_shows_any_moment_and_returns() {
        let (mut r, mut p) = range(4.0);
        r.fire(&mut p, 0.0).unwrap();
        play(&mut p, |p| p.waiting.is_none() && p.replayable().is_some());
        let live = p.live;
        let (from, to) = p.take.as_ref().unwrap().span();
        p.scrub(from - 1.0, true);
        p.advance(TICK);
        assert_eq!(p.at(), from);
        p.scrub(to + 99.0, true);
        assert_eq!(p.at(), live.min(to));
        p.scrub(from, false);
        play(&mut p, |p| p.replay.is_none());
        assert_eq!(p.live, live);
    }

    /// A shot at the side of a tank with damage that stays.
    fn at_a_tank(tank: &str, cell_mm: f32) -> (Range, Player) {
        let (mut r, mut p) = range(cell_mm);
        r.persist_damage = true;
        r.setup.plates.clear();
        r.add_tank(tank, Facing::Side, V2::ZERO, &mut p).unwrap();
        r.gun.aim_mm = 1300.0;
        r.solve_aim();
        finish(&mut p);
        r.fire(&mut p, 0.0).unwrap();
        (r, p)
    }

    /// Firing again does not run the last shot again up to what is on screen: that is ready, and
    /// comes to the same world.
    #[test]
    fn firing_again_starts_at_once() {
        let (mut r, mut p) = at_a_tank("hartmann", 4.0);
        for shown in [20, 200, 600] {
            for _ in 0..shown {
                p.advance(TICK);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            while p.waiting.is_some() || p.worker.shown().lag() > 0 {
                p.advance(Tick { speed: 0.0, ..TICK });
            }
            let step = p.frame().unwrap().step;
            r.fire(&mut p, 0.0).unwrap();
            while p.waiting.is_some() {
                p.advance(TICK);
            }
            assert_eq!(p.again, 0);
            assert_eq!(p.base.as_ref().unwrap().sim.steps, step);
        }
        finish(&mut p);
        assert_eq!(end_hash(&p).1, rerun_hash(&p, &r.data));
    }

    /// Edits and shots that follow each other faster than the display hears that the first has
    /// begun do not start over either.
    #[test]
    fn two_things_at_once_start_at_once() {
        let pause = || std::thread::sleep(std::time::Duration::from_millis(100));
        let (mut r, mut p) = at_a_tank("hartmann", 4.0);
        for _ in 0..3 {
            play(&mut p, |p| p.waiting.is_none() && p.live > 0.5);
            while p.worker.shown().lag() > 0 {
                p.advance(Tick { speed: 0.0, ..TICK });
            }
            let step = p.frame().unwrap().step;
            for drag in 0..5 {
                r.setup.dummies[0].at.x += 5.0;
                r.move_dummy(0, &mut p);
                if drag % 2 == 0 {
                    pause(); // (It begins, but nobody looks.)
                }
            }
            r.fire(&mut p, 0.0).unwrap();
            while p.waiting.is_some() {
                p.advance(TICK);
            }
            assert_eq!((p.again, p.base.as_ref().unwrap().sim.steps), (0, step));
        }
        finish(&mut p);
        assert_eq!(end_hash(&p).1, rerun_hash(&p, &r.data));
    }

    /// How long that takes, at the finest cells, played at 120 fps.
    /// cargo test --release -p overmatch how_long -- --ignored --nocapture
    #[test]
    #[ignore = "a measurement"]
    fn how_long_firing_again_takes() {
        use std::time::{Duration, Instant};
        let frame = Duration::from_secs_f64(TICK.dt);
        let busy = frame.mul_f64(0.4);
        for cell_mm in [2.0, 4.0] {
            for (what, after_s) in [("decided", 0.0), ("2 s later", 2.0), ("8 s later", 8.0)] {
                let (mut r, mut p) = at_a_tank("hartmann", cell_mm);
                let mut left = None;
                while left != Some(0) {
                    let t = Instant::now();
                    p.advance(TICK);
                    if p.report().is_some_and(|r| r.outcome.is_some()) && p.waiting.is_none() {
                        left = Some(left.map_or((after_s / TICK.dt) as u32, |n: u32| n - 1));
                    }
                    // (Drawing keeps the machine awake, which counts: the clock of an idle one is
                    // low.)
                    while t.elapsed() < busy {
                        std::hint::spin_loop();
                    }
                    std::thread::sleep(frame.saturating_sub(t.elapsed()));
                }
                let lag = p.worker.shown().lag();
                let t = Instant::now();
                r.fire(&mut p, 0.0).unwrap();
                while p.waiting.is_some() {
                    p.advance(TICK);
                    std::thread::yield_now();
                }
                println!(
                    "{cell_mm} mm, {what}: {:.1} ms, {} steps run again (the copy was {lag} behind)",
                    t.elapsed().as_secs_f64() * 1e3,
                    p.again
                );
            }
        }
    }

    /// How long playback has to wait for the sim, at the finest cells, played at 120 fps.
    /// cargo test --release -p overmatch how_long_playback -- --ignored --nocapture
    #[test]
    #[ignore = "a measurement"]
    fn how_long_playback_waits() {
        use std::time::{Duration, Instant};
        for tank in ["hartmann", "kupol", "warden"] {
            let (_r, mut p) = at_a_tank(tank, 2.0);
            let t0 = Instant::now();
            let mut took = Vec::new();
            while p.computing() {
                let t = Instant::now();
                p.advance(TICK);
                took.push(t.elapsed());
                std::thread::sleep(Duration::from_secs_f64(TICK.dt).saturating_sub(t.elapsed()));
            }
            took.sort();
            println!(
                "{tank}: {} waits, {:.2} s in all; computed in {:.1} s; to show a frame takes {:.2?}, \
                 99 of 100 {:.2?}, at most {:.2?}",
                p.lead.stalls,
                p.lead.stalled_s,
                t0.elapsed().as_secs_f64(),
                took[took.len() / 2],
                took[took.len() * 99 / 100],
                took[took.len() - 1],
            );
        }
    }
}
