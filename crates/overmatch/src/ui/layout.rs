//! Where the panels are, in logical pixels, and the arithmetic of sliders and bars.

use bevy::math::{Rect, Vec2};

/// Gap to the window edge and between panels.
pub const GAP: f32 = 10.0;
pub const TOP_H: f32 = 40.0;
pub const TOP_LEFT_W: f32 = 340.0;
pub const TABS_W: f32 = 460.0;
pub const TOP_RIGHT_W: f32 = 124.0;
pub const PARTS_W: f32 = 236.0;
pub const PARTS_H: f32 = 498.0;
pub const INSPECTOR_W: f32 = 252.0;
pub const INSPECTOR_H: f32 = 420.0;
pub const TIME_W: f32 = 480.0;
pub const TIME_H: f32 = 44.0;
pub const TIMELINE_H: f32 = 46.0;
pub const GUN_W: f32 = 544.0;
pub const GUN_H: f32 = 112.0;
pub const PICKER_W: f32 = 384.0;
/// What firing now would do: above the gun, with room for a fourth bar.
pub const ODDS_W: f32 = 252.0;
pub const ODDS_H: f32 = 132.0;
/// The line of the Damage view, under the tabs.
pub const SUMMARY_W: f32 = 560.0;
pub const SUMMARY_H: f32 = 70.0;
/// Room for one shell in the picker.
pub const SHELL_H: f32 = 172.0;
/// The editor's tool bar, and its readout of weight and line of sight.
pub const TOOLS_W: f32 = 650.0;
pub const READOUT_W: f32 = 300.0;
pub const READOUT_H: f32 = 150.0;
/// The smallest window the panels fit in.
pub const MIN_WINDOW: Vec2 = Vec2::new(1120.0, 680.0);

/// Segments of a slider.
pub const STEPS: usize = 14;

/// A slider's range and the step its values snap to.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl Scale {
    /// Filled segments for a value. Only the very minimum shows none.
    pub fn filled(self, v: f64) -> usize {
        let f = (v - self.min) / (self.max - self.min);
        let n = (f * STEPS as f64).round() as usize;
        if f > 0.0 { n.clamp(1, STEPS) } else { 0 }
    }

    /// The value at a place along the slider (0 = left end, 1 = right end).
    pub fn at(self, f: f32) -> f64 {
        let v = self.min + (self.max - self.min) * f.clamp(0.0, 1.0) as f64;
        ((v / self.step).round() * self.step).clamp(self.min, self.max)
    }
}

/// Place something of `size` above the point `at`, inside the window and clear of the panels
/// at the top.
pub fn above(at: Vec2, size: Vec2, window: Vec2) -> Vec2 {
    let top = TOP_H + 2.0 * GAP;
    let p = at - Vec2::new(size.x * 0.5, size.y + GAP);
    let max = (window - size - GAP).max(Vec2::new(GAP, top));
    p.clamp(Vec2::new(GAP, top), max)
}

/// In the middle, or where the panel at its left ends.
fn tabs_place(w: f32) -> Rect {
    let x = ((w - TABS_W) * 0.5).max(2.0 * GAP + TOP_LEFT_W);
    Rect::new(x, GAP, x + TABS_W, GAP + TOP_H)
}

/// The panels' places while the editor is open.
pub fn editor_places(window: Vec2) -> Vec<(&'static str, Rect)> {
    let Vec2 { x: w, y: h } = window;
    let at = |x: f32, y: f32, pw: f32, ph: f32| Rect::new(x, y, x + pw, y + ph);
    let mut v = places(window, 0);
    v.retain(|p| !["time", "timeline", "gun", "odds", "summary"].contains(&p.0));
    v.push(("tools", at(GAP, h - GAP - TIME_H, TOOLS_W, TIME_H)));
    let (x, y) = (w - GAP - READOUT_W, h - GAP - READOUT_H);
    v.push(("readout", at(x, y, READOUT_W, READOUT_H)));
    v
}

/// The panels' places in a window, with the shell picker open or closed.
pub fn places(window: Vec2, picker: usize) -> Vec<(&'static str, Rect)> {
    let Vec2 { x: w, y: h } = window;
    let at = |x: f32, y: f32, pw: f32, ph: f32| Rect::new(x, y, x + pw, y + ph);
    let body = TOP_H + 2.0 * GAP;
    let mut v = vec![
        ("title", at(GAP, GAP, TOP_LEFT_W, TOP_H)),
        ("tabs", tabs_place(w)),
        (
            "buttons",
            at(w - GAP - TOP_RIGHT_W, GAP, TOP_RIGHT_W, TOP_H),
        ),
        ("parts", at(GAP, body, PARTS_W, PARTS_H)),
        ("time", at(GAP, h - GAP - TIME_H, TIME_W, TIME_H)),
        (
            "timeline",
            at(GAP, h - 2.0 * GAP - TIME_H - TIMELINE_H, TIME_W, TIMELINE_H),
        ),
        ("gun", at(w - GAP - GUN_W, h - GAP - GUN_H, GUN_W, GUN_H)),
    ];
    // (Level with the gun's left end; the picker moves it aside.)
    let room = if picker > 0 { PICKER_W } else { INSPECTOR_W };
    let x = (w - GAP - GUN_W).min(w - 2.0 * GAP - room - ODDS_W);
    let y = h - 2.0 * GAP - GUN_H - ODDS_H;
    v.push(("odds", at(x, y, ODDS_W, ODDS_H)));
    // (In the middle of what the panels at the sides leave free, the widest of them counted: it
    // stays where it is when one opens.)
    let right = w - 2.0 * GAP - INSPECTOR_W.max(PICKER_W);
    let left = 2.0 * GAP + PARTS_W;
    let wide = SUMMARY_W.min(right - left);
    let x = 0.5 * (left + right - wide);
    v.push(("summary", at(x, body, wide, SUMMARY_H)));
    if picker > 0 {
        let ph = picker as f32 * SHELL_H + 12.0;
        let y = h - 2.0 * GAP - GUN_H - ph;
        v.push(("picker", at(w - GAP - PICKER_W, y, PICKER_W, ph)));
    } else {
        let x = w - GAP - INSPECTOR_W;
        v.push(("inspector", at(x, body, INSPECTOR_W, INSPECTOR_H)));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_never_overlap_or_leave_the_window() {
        for window in [
            MIN_WINDOW,
            Vec2::new(1440.0, 860.0),
            Vec2::new(1728.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            // (Three shells take a taller window; more than that will need scrolling.)
            let most = if window == MIN_WINDOW { 2 } else { 3 };
            let range = [0, 2, most].map(|picker| places(window, picker));
            for v in range.into_iter().chain([editor_places(window)]) {
                let inside = Rect::from_corners(Vec2::ZERO, window);
                for (i, (a, ra)) in v.iter().enumerate() {
                    assert_eq!(inside.intersect(*ra), *ra, "{a} leaves {window}");
                    for (b, rb) in &v[i + 1..] {
                        assert!(ra.intersect(*rb).is_empty(), "{a} covers {b} in {window}");
                    }
                }
            }
        }
    }

    #[test]
    fn sliders_snap_and_stay_in_range() {
        let s = Scale {
            min: 2.0,
            max: 400.0,
            step: 5.0,
        };
        assert_eq!((s.at(-1.0), s.at(2.0)), (2.0, 400.0));
        assert_eq!(s.at(0.2), 80.0);
        assert_eq!(
            (s.filled(2.0), s.filled(5.0), s.filled(400.0)),
            (0, 1, STEPS)
        );
        // Where a value is drawn, a click gives about that value back.
        for v in [50.0, 120.0, 315.0] {
            let back = s.at(s.filled(v) as f32 / STEPS as f32);
            assert!((back - v).abs() <= 400.0 / STEPS as f64, "{v} -> {back}");
        }
    }

    #[test]
    fn the_action_bar_stays_in_view() {
        let (size, window) = (Vec2::new(340.0, 38.0), Vec2::new(1440.0, 860.0));
        for at in [
            Vec2::new(700.0, 400.0),
            Vec2::new(-500.0, -90.0),
            Vec2::new(5000.0, 5000.0),
        ] {
            let p = above(at, size, window);
            assert!(p.x >= GAP && p.x + size.x <= window.x);
            assert!(p.y >= TOP_H + GAP && p.y + size.y <= window.y);
        }
        assert_eq!(
            above(Vec2::new(700.0, 400.0), size, window),
            Vec2::new(530.0, 352.0)
        );
    }
}
