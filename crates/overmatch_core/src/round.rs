//! Real rounds: a shell's layout drawn from a profile of the real round (its proportions, nose,
//! caps, driving band, core, filler and tracer cavity, in mm), rather than typed in by hand. The
//! layout comes out as the picture `ShellDef::layout` always was, at a fine drawing step, and is
//! sampled into cells at whatever cell size is played, as before; so a new round of an existing type
//! is only numbers (the base of a future shell builder).
//!
//! The parts are solids of revolution about the axis, measured from the base (`a`, mm) and out from
//! the axis (`r`, mm). Noses are tangent ogives: the curve that leaves the body's side smoothly and
//! closes to a point over the given length (cut flat where a meplat is given).

use serde::{Deserialize, Serialize};

/// Size of a character of a drawn layout, mm. (Fine enough that 2 mm cells sample it smoothly.)
pub const DRAW_MM: f64 = 0.5;

/// The shape of a round and of the parts in it. The characters are the shell's legend entries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoundProfile {
    /// The body (the shot itself, or the case of a filled shell).
    pub body: char,
    /// Where the body's nose ends, mm from the base (the whole round if not given; less under a cap
    /// or a windshield).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_mm: Option<f64>,
    /// Length of the body's nose curve, mm.
    pub ogive_mm: f64,
    /// The flat at its tip, mm across.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub meplat_mm: f64,
    /// A tapered base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boattail: Option<Boattail>,
    /// A body narrower than the bore ahead of its rear flange (sub-calibre shot in a light carrier).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waist: Option<Waist>,
    /// The soft band that grips the rifling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<Band>,
    /// A cap over the body's nose (APC, APCBC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<Cap>,
    /// A hollow pointed windshield in front of everything (a ballistic cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windshield: Option<Windshield>,
    /// A hard core inside the body (APCR's tungsten in an aluminium carrier).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<Core>,
    /// The cavity of explosive filler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler: Option<Cavity>,
    /// The empty cavity of the tracer in the base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracer: Option<Tracer>,
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boattail {
    pub len_mm: f64,
    /// Across the very base, mm.
    pub base_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waist {
    /// Where the flange ends, mm from the base.
    pub from_mm: f64,
    pub dia_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Band {
    pub ch: char,
    pub from_mm: f64,
    pub width_mm: f64,
    /// How deep it sits in the body, mm.
    pub depth_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cap {
    pub ch: char,
    /// Where it starts on the body's side, mm from the base.
    pub from_mm: f64,
    /// Where its nose ends, mm from the base.
    pub tip_mm: f64,
    /// Length of its nose curve, mm.
    pub ogive_mm: f64,
    /// The flat at its tip, mm across.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub meplat_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Windshield {
    pub ch: char,
    /// Where it starts, mm from the base; it closes to a point at the round's tip.
    pub from_mm: f64,
    /// Its wall, mm.
    pub wall_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Core {
    pub ch: char,
    pub from_mm: f64,
    pub len_mm: f64,
    pub dia_mm: f64,
    /// Length of its nose curve, mm.
    pub ogive_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cavity {
    pub ch: char,
    pub from_mm: f64,
    pub len_mm: f64,
    pub dia_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tracer {
    pub len_mm: f64,
    pub dia_mm: f64,
}

/// Radius of a tangent ogive of base radius `big` and length `long`, `x` mm behind its point
/// (none in front of the point); never below half the meplat.
fn ogive(big: f64, long: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= long {
        return big;
    }
    let rho = (big * big + long * long) / (2.0 * big);
    // (Measured from the base of the ogive.)
    let from_base = long - x;
    (rho * rho - from_base * from_base).max(0.0).sqrt() + big - rho
}

/// A nose of radius `big` whose curve is `long` and that ends at `tip` (mm from the base), flat
/// across `flat` at its end: its radius at `a`.
fn nose(big: f64, long: f64, tip: f64, flat: f64, a: f64) -> f64 {
    if a > tip {
        return 0.0;
    }
    // (The flat cuts the point off: the curve runs on to a point beyond the tip.)
    let half = 0.5 * flat.min(2.0 * big);
    let past = if half > 0.0 {
        // How far behind the point the curve is as wide as the flat.
        let (mut lo, mut hi) = (0.0, long);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if ogive(big, long, mid) < half {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    } else {
        0.0
    };
    ogive(big, long, tip + past - a)
}

impl RoundProfile {
    /// The layout picture of a round `length` x `caliber` mm: rows across the calibre, columns
    /// from the base to the nose, a character of `DRAW_MM` each.
    pub fn draw(&self, length: f64, caliber: f64) -> Vec<String> {
        let cols = (length / DRAW_MM).round().max(1.0) as usize;
        let rows = (caliber / DRAW_MM).round().max(1.0) as usize;
        (0..rows)
            .map(|row| {
                let y = 0.5 * caliber - (row as f64 + 0.5) * caliber / rows as f64;
                (0..cols)
                    .map(|col| {
                        let a = (col as f64 + 0.5) * length / cols as f64;
                        self.at(a, y.abs(), length, caliber)
                    })
                    .collect()
            })
            .collect()
    }

    /// Radius of the body at `a`.
    fn body_r(&self, a: f64, length: f64, big: f64) -> f64 {
        let tip = self.body_mm.unwrap_or(length);
        let side = match self.boattail {
            Some(b) if a < b.len_mm => {
                let base = 0.5 * b.base_mm;
                base + (big - base) * a / b.len_mm
            }
            _ => big,
        };
        let (side, big) = match self.waist {
            Some(w) => {
                let thin = 0.5 * w.dia_mm;
                (if a >= w.from_mm { side.min(thin) } else { side }, thin)
            }
            None => (side, big),
        };
        side.min(nose(big, self.ogive_mm, tip, self.meplat_mm, a))
    }

    /// What is at `a` along the axis, `r` out from it: a legend character, or '.' for nothing.
    pub fn at(&self, a: f64, r: f64, length: f64, caliber: f64) -> char {
        let big = 0.5 * caliber;
        if let Some(t) = self.tracer
            && a < t.len_mm
            && r < 0.5 * t.dia_mm
        {
            return '.';
        }
        let body = self.body_r(a, length, big);
        if r < body {
            if let Some(c) = self.core
                && a >= c.from_mm
                && r < nose(0.5 * c.dia_mm, c.ogive_mm, c.from_mm + c.len_mm, 0.0, a)
            {
                return c.ch;
            }
            if let Some(f) = self.filler
                && a >= f.from_mm
                && a < f.from_mm + f.len_mm
            {
                // (Its front closes in at 45 degrees.)
                let room = (f.from_mm + f.len_mm - a).min(0.5 * f.dia_mm);
                if r < room {
                    return f.ch;
                }
            }
            if let Some(b) = self.band
                && a >= b.from_mm
                && a < b.from_mm + b.width_mm
                && r >= big - b.depth_mm
            {
                return b.ch;
            }
            return self.body;
        }
        if let Some(c) = self.cap
            && a >= c.from_mm
            && r < nose(big, c.ogive_mm, c.tip_mm, c.meplat_mm, a)
        {
            return c.ch;
        }
        if let Some(w) = self.windshield
            && a >= w.from_mm
        {
            let big = self.waist.map_or(big, |w| 0.5 * w.dia_mm);
            let outer = |a: f64| nose(big, length - w.from_mm, length, 0.0, a);
            // (Its wall is as thick across as it is: near the point, where it slopes steeply, that
            // is more along the axis than out from it.)
            // Its point is solid.
            let point = a > length - 3.0 * w.wall_mm;
            if r < outer(a) && (point || r >= outer(a) - w.wall_mm || r >= outer(a + w.wall_mm)) {
                return w.ch;
            }
        }
        '.'
    }

    /// The legend characters it draws.
    pub fn chars(&self) -> Vec<char> {
        let mut all = vec![self.body];
        all.extend(self.band.map(|b| b.ch));
        all.extend(self.cap.map(|c| c.ch));
        all.extend(self.windshield.map(|w| w.ch));
        all.extend(self.core.map(|c| c.ch));
        all.extend(self.filler.map(|f| f.ch));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tangent ogive leaves the side smoothly and closes to a point; a meplat cuts it flat.
    #[test]
    fn noses_close_smoothly() {
        let (big, long) = (38.1, 100.0);
        assert!((ogive(big, long, long) - big).abs() < 1e-9);
        assert!(ogive(big, long, 1e-6) < 0.05);
        // (Its slope where it leaves the side is nil.)
        assert!(big - ogive(big, long, long - 1.0) < 0.01);
        let r = nose(big, long, 300.0, 20.0, 300.0 - 1e-6);
        assert!((r - 10.0).abs() < 0.05, "{r}");
        assert_eq!(nose(big, long, 300.0, 20.0, 300.1), 0.0);
    }

    /// The parts land where they are put.
    #[test]
    fn a_capped_round_is_drawn_part_by_part() {
        let p = RoundProfile {
            body: 'S',
            body_mm: Some(300.0),
            ogive_mm: 80.0,
            meplat_mm: 0.0,
            boattail: Some(Boattail {
                len_mm: 20.0,
                base_mm: 60.0,
            }),
            waist: None,
            band: Some(Band {
                ch: 'B',
                from_mm: 40.0,
                width_mm: 15.0,
                depth_mm: 3.0,
            }),
            cap: Some(Cap {
                ch: 'C',
                from_mm: 200.0,
                tip_mm: 320.0,
                ogive_mm: 60.0,
                meplat_mm: 30.0,
            }),
            windshield: Some(Windshield {
                ch: 'A',
                from_mm: 280.0,
                wall_mm: 3.0,
            }),
            core: None,
            filler: Some(Cavity {
                ch: 'F',
                from_mm: 30.0,
                len_mm: 50.0,
                dia_mm: 20.0,
            }),
            tracer: Some(Tracer {
                len_mm: 20.0,
                dia_mm: 16.0,
            }),
        };
        let (len, cal) = (380.0, 76.2);
        let at = |a: f64, r: f64| p.at(a, r, len, cal);
        assert_eq!(at(5.0, 2.0), '.', "tracer");
        assert_eq!(at(5.0, 29.0), 'S', "boattail");
        assert_eq!(at(5.0, 37.0), '.', "boattail");
        assert_eq!(at(45.0, 37.0), 'B', "band");
        assert_eq!(at(50.0, 5.0), 'F', "filler");
        assert_eq!(at(150.0, 30.0), 'S', "body");
        assert_eq!(at(290.0, 2.0), 'S', "nose");
        assert_eq!(at(290.0, 30.0), 'C', "cap");
        assert_eq!(at(340.0, 0.0), '.', "inside the windshield");
        let outer = nose(38.1, 100.0, 380.0, 0.0, 340.0);
        assert_eq!(at(340.0, outer - 1.0), 'A', "windshield");
        let rows = p.draw(len, cal);
        assert_eq!(rows.len(), (cal / DRAW_MM).round() as usize);
        assert!(rows.iter().all(|r| r.chars().count() == 760));
    }
}
