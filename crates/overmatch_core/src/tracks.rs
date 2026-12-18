//! Where fragments have been: what the Damage view draws of a shot. Taken by the recorder from
//! the particles it sees; like everything in a recording it only reads the sim.

use crate::debris::{Debris, DebrisKind};

/// A straight piece of a fragment's path, in mm, and when it was flown, s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub start: f64,
    pub end: f64,
    pub kind: DebrisKind,
}

impl Stretch {
    /// How far it had come at a time: none if it had not set out yet.
    pub fn reached(&self, time: f64) -> Option<(f32, f32)> {
        if time < self.start {
            return None;
        }
        let share = ((time - self.start) / (self.end - self.start).max(1e-12)).min(1.0) as f32;
        let (a, b) = (self.from, self.to);
        Some((a.0 + (b.0 - a.0) * share, a.1 + (b.1 - a.1) * share))
    }
}

/// A path bends where its direction has changed by this much (a sine: about 2 degrees).
const BEND: f32 = 0.035;
/// The longest piece, mm: what is flown is to be seen before it ends somewhere far away.
const LONGEST_MM: f32 = 250.0;
/// How far the last sighting may lie from where the piece, flown straight and at one speed, puts
/// it, mm: a fragment that slows down (or turns) a lot within one piece starts a new one.
const OFF_MM: f32 = 3.0;
/// Pieces kept of one recording. (A shot into a tank makes a few thousand.)
const MOST: usize = 60_000;

/// Which fragment: its number and where it started. (The numbers begin anew with every shot, and
/// there may be fragments of earlier ones.)
type Key = (u32, u32, u32);

fn key(d: &Debris) -> Key {
    (d.id, d.ox.to_bits(), d.oy.to_bits())
}

/// A fragment on its way.
#[derive(Clone, Copy)]
struct Flight {
    key: Key,
    kind: DebrisKind,
    from: (f32, f32),
    start: f64,
    /// Where it was seen last, and when.
    at: (f32, f32),
    time: f64,
}

impl Flight {
    fn stretch(&self) -> Option<Stretch> {
        (self.at != self.from).then_some(Stretch {
            from: self.from,
            to: self.at,
            start: self.start,
            end: self.time,
            kind: self.kind,
        })
    }

    /// Going on to `p` at `time`: does it keep its direction, and about its speed?
    fn straight_to(&self, p: (f32, f32), time: f64) -> bool {
        let (ax, ay) = (self.at.0 - self.from.0, self.at.1 - self.from.1);
        let (bx, by) = (p.0 - self.at.0, p.1 - self.at.1);
        let (a, b) = (ax.hypot(ay), bx.hypot(by));
        if a == 0.0 || b == 0.0 {
            return true;
        }
        // (Where the piece from `from` to `p` would have put it when it was last seen.)
        let share = ((self.time - self.start) / (time - self.start).max(1e-12)) as f32;
        let (sx, sy) = (
            self.from.0 + (p.0 - self.from.0) * share,
            self.from.1 + (p.1 - self.from.1) * share,
        );
        a + b <= LONGEST_MM
            && ax * bx + ay * by > 0.0
            && (ax * by - ay * bx).abs() <= BEND * a * b
            && (sx - self.at.0).hypot(sy - self.at.1) <= OFF_MM
    }
}

/// Follows the particles of a sim from one look to the next.
#[derive(Default)]
pub(crate) struct Tracker {
    /// In the order of their keys.
    flying: Vec<Flight>,
    made: usize,
}

impl Tracker {
    /// The particles as they are now. What has been flown since goes to `out`.
    pub fn look(&mut self, all: &[Debris], time: f64, out: &mut Vec<Stretch>) {
        let old = std::mem::take(&mut self.flying);
        let mut gone = vec![true; old.len()];
        let mut guess = 0;
        let mut ended = |f: &Flight, out: &mut Vec<Stretch>| {
            if self.made < MOST
                && let Some(s) = f.stretch()
            {
                self.made += 1;
                out.push(s);
            }
        };
        for d in all.iter().filter(|d| d.alive) {
            // (Nearly always the one after the last.)
            let was = match old.get(guess) {
                Some(f) if f.key == key(d) => Some(guess),
                _ => old.binary_search_by_key(&key(d), |f| f.key).ok(),
            };
            let p = (d.x, d.y);
            let Some(n) = was else {
                if !d.resting {
                    self.flying.push(Flight {
                        key: key(d),
                        kind: d.kind,
                        from: p,
                        start: time,
                        at: p,
                        time,
                    });
                }
                continue;
            };
            guess = n + 1;
            gone[n] = false;
            let mut f = old[n];
            if !f.straight_to(p, time) {
                ended(&f, out);
                (f.from, f.start) = (f.at, f.time);
            }
            (f.at, f.time) = (p, time);
            if d.resting {
                ended(&f, out);
            } else {
                self.flying.push(f);
            }
        }
        for (f, _) in old.iter().zip(gone).filter(|f| f.1) {
            ended(f, out);
        }
        if !self.flying.is_sorted_by_key(|f| f.key) {
            self.flying.sort_unstable_by_key(|f| f.key);
        }
    }

    /// Let go of everything that is still in the air, as far as it has come.
    pub fn finish(&mut self, out: &mut Vec<Stretch>) {
        for f in &mut self.flying {
            if self.made < MOST
                && let Some(s) = f.stretch()
            {
                self.made += 1;
                out.push(s);
            }
            (f.from, f.start) = (f.at, f.time);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LONGEST_MM, Stretch, key};
    use crate::recording::{Batch, Recorder, Recording};
    use crate::scenario::ScenarioSpec;
    use crate::{GameData, Resolution, Sim, SimParams};
    use std::collections::BTreeMap;

    /// Every fragment is on its track whenever the recorder looks; and no track is longer than it can
    /// be, or was flown faster than anything flies. With rubble of an earlier shot lying about, and
    /// with fragments of one still in the air.
    #[test]
    fn tracks_go_where_the_fragments_went() {
        let res = Resolution { cell_mm: 4.0 };
        let spec = ScenarioSpec::single_plate(res, "rha", 60.0, 20.0, "ap", 900.0);
        let data = GameData::embedded();
        for after_s in [0.0, 5e-3, 0.5] {
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
            if after_s > 0.0 {
                // (Slower than the next one: at 900 m/s every fragment has left the world by 0.1 s.)
                let mut first = spec.fire_command();
                first.vel = first.vel * (600.0 / 900.0);
                sim.fire(&first);
                while sim.time < after_s {
                    sim.step();
                }
                assert!(sim.debris.iter().any(|d| d.alive), "{after_s}");
            }
            // (Next to the hole.)
            let mut shot = spec.fire_command();
            shot.pos_mm.y += if after_s > 0.0 { 150.0 } else { 0.0 };
            sim.fire(&shot);
            let mut rec = Recording::new(&sim);
            let mut recorder = Recorder::new(&sim, 0);
            let mut seen = Vec::new();
            // Where each was seen first, and whether it was seen anywhere else after that. (One that
            // comes to rest before the next look has no track.)
            let mut looks = BTreeMap::new();
            let start = sim.time;
            while sim.time < start + 4e-3 {
                let mut b = Batch::default();
                recorder.observe(&sim, &mut b);
                rec.extend(b);
                if recorder.debris_time() == sim.time {
                    let flying = sim.debris.iter().filter(|d| d.alive && !d.resting);
                    for d in flying {
                        let at = (d.x, d.y);
                        let first = looks.entry(key(d)).or_insert((at, false));
                        first.1 |= first.0 != at;
                        if rec.frames.len().is_multiple_of(20) {
                            seen.push((key(d), sim.time, at));
                        }
                    }
                }
                sim.step();
            }
            let mut b = Batch::default();
            recorder.finish(&sim, &mut b);
            rec.extend(b);
            assert!(seen.len() > 1000 && rec.tracks.len() > 100);
            let mut worst = 0.0f32;
            let moved = seen.iter().filter(|s| looks[&s.0].1);
            for &(_, time, (x, y)) in moved.step_by(7) {
                let on = rec.tracks.iter().filter(|s| s.end >= time - 1e-9);
                let off = on.filter_map(|s| s.reached(time));
                let off = off.map(|p| (p.0 - x).hypot(p.1 - y));
                worst = worst.max(off.fold(f32::MAX, f32::min));
            }
            assert!(worst < 8.0, "{worst} mm off, {after_s} s after a shot");
            let mm = |s: &Stretch| (s.to.0 - s.from.0).hypot(s.to.1 - s.from.1);
            let long = rec.tracks.iter().map(mm).fold(0.0, f32::max);
            // (One that starts inside a cell is put outside it at once: a few cells in no time.)
            let flown = |s: &Stretch| mm(s) as f64 - 25.0;
            let speed = |s: &Stretch| flown(s) * 1e-3 / (s.end - s.start);
            let fast = rec.tracks.iter().map(speed).fold(0.0, f64::max);
            let n = rec.tracks.len();
            println!("{after_s} s: {n} pieces, {worst} mm off, {long} mm long, {fast} m/s");
            assert!(fast < 1300.0, "{fast} m/s, {after_s} s after a shot");
            assert!(
                long < 1.2 * LONGEST_MM,
                "{long} mm, {after_s} s after a shot"
            );
        }
    }
}
