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
/// What firing now would do: above the gun, with room for a fourth bar.
pub const ODDS_W: f32 = 252.0;
pub const ODDS_H: f32 = 132.0;
/// The line of the Damage view, under the tabs.
pub const SUMMARY_W: f32 = 560.0;
pub const SUMMARY_H: f32 = 70.0;
/// Room for one shell in the picker, and for one without its description and ratings.
pub const SHELL_W: f32 = 384.0;
pub const SHELL_H: f32 = 172.0;
pub const SHELL_SHORT_W: f32 = 288.0;
pub const SHELL_SHORT_H: f32 = 68.0;
/// Above and below the shells in the picker, together.
const PICKER_PAD: f32 = 12.0;
/// The editor's tool bar, and its readout of weight and line of sight.
pub const TOOLS_W: f32 = 650.0;
pub const READOUT_W: f32 = 300.0;
pub const READOUT_H: f32 = 150.0;
/// In a level: how far along it is, the hint under the time controls, and the shop.
pub const OBJECTIVE_H: f32 = 330.0;
pub const HINT_H: f32 = 18.0;
pub const SHOP_W: f32 = 456.0;
/// What the shop needs besides its rows.
const SHOP_FRAME: f32 = 148.0;
/// In the list of levels: the stars in the corner, and the panel about the one picked.
pub const STARS_W: f32 = 150.0;
pub const DETAIL_W: f32 = 384.0;
/// Cards side by side.
pub const CARDS: usize = 3;
pub const CARD_GAP: f32 = 8.0;
/// The panel when a level is over.
pub const RESULT_W: f32 = 460.0;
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

/// How the shell picker shows its shells in a window.
#[derive(Clone, Copy, Debug)]
pub struct PickerGrid {
    pub cols: usize,
    /// Of one shell.
    pub wide: f32,
    /// Of all of them, with what is above and below.
    pub high: f32,
    /// Without descriptions and ratings.
    pub short: bool,
}

/// `n` shells in as many columns as they need, and cut short where even that is not enough.
pub fn picker_grid(window: Vec2, n: usize) -> PickerGrid {
    // (The prediction stays beside it.)
    let room = Vec2::new(
        window.x - 4.0 * GAP - PARTS_W - ODDS_W,
        window.y - 4.0 * GAP - TOP_H - GUN_H - PICKER_PAD,
    );
    let grid = |wide: f32, high: f32, short: bool| {
        let most = ((room.x / wide) as usize).max(1);
        let rows = |y: f32| ((y / high) as usize).max(1);
        let mut cols = n.div_ceil(rows(room.y)).max(1);
        if cols > 1 {
            // (More than one column reaches under the line of the Damage view.)
            cols = n.div_ceil(rows(room.y - SUMMARY_H - GAP));
        }
        let high = n.div_ceil(cols.min(most)) as f32 * high + PICKER_PAD;
        let grid = PickerGrid {
            cols: cols.min(most),
            wide,
            high,
            short,
        };
        (cols <= most, grid)
    };
    match grid(SHELL_W, SHELL_H, false) {
        (true, full) => full,
        _ => grid(SHELL_SHORT_W, SHELL_SHORT_H, true).1,
    }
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
    let grid = picker_grid(window, picker);
    let (pw, ph) = (grid.cols as f32 * grid.wide, grid.high);
    let room = if picker > 0 { pw } else { INSPECTOR_W };
    let x = (w - GAP - GUN_W).min(w - 2.0 * GAP - room - ODDS_W);
    let y = h - 2.0 * GAP - GUN_H - ODDS_H;
    v.push(("odds", at(x, y, ODDS_W, ODDS_H)));
    // (In the middle of what the panels at the sides leave free, the widest of them counted: it
    // stays where it is when one opens.)
    let right = w - 2.0 * GAP - INSPECTOR_W.max(SHELL_W);
    let left = 2.0 * GAP + PARTS_W;
    let wide = SUMMARY_W.min(right - left);
    let x = 0.5 * (left + right - wide);
    v.push(("summary", at(x, body, wide, SUMMARY_H)));
    if picker > 0 {
        let y = h - 2.0 * GAP - GUN_H - ph;
        v.push(("picker", at(w - GAP - pw, y, pw, ph)));
    } else {
        let x = w - GAP - INSPECTOR_W;
        v.push(("inspector", at(x, body, INSPECTOR_W, INSPECTOR_H)));
    }
    v
}

/// Height of a row of the shop with `n` shells in it.
pub fn shop_row(window: Vec2, n: usize) -> f32 {
    let room = window.y - TOP_H - 4.0 * GAP - GUN_H - SHOP_FRAME;
    (room / n.max(1) as f32).floor().clamp(40.0, 84.0)
}

/// The panels' places in a level, with so many shells in the shop if it is open.
pub fn level_places(window: Vec2, shop: usize) -> Vec<(&'static str, Rect)> {
    let mut v = places(window, 0);
    v.retain(|p| !["parts", "inspector"].contains(&p.0));
    for (name, r) in &mut v {
        match *name {
            "time" => r.min.y -= HINT_H,
            "timeline" => *r = Rect::new(r.min.x, r.min.y - HINT_H, r.max.x, r.max.y - HINT_H),
            // (The shop moves it aside.)
            "odds" if shop > 0 => {
                let x = r.min.x.min(window.x - 2.0 * GAP - SHOP_W - ODDS_W);
                (r.min.x, r.max.x) = (x, x + ODDS_W);
            }
            // (Between the objective and the shop, open or not: it stays where it is.)
            "summary" => {
                let (left, right) = (2.0 * GAP + PARTS_W, window.x - 2.0 * GAP - SHOP_W);
                let wide = SUMMARY_W.min(right - left);
                r.min.x = 0.5 * (left + right - wide);
                r.max.x = r.min.x + wide;
            }
            _ => {}
        }
    }
    let body = TOP_H + 2.0 * GAP;
    let corner = Vec2::new(GAP, body);
    let size = Vec2::new(PARTS_W, OBJECTIVE_H);
    v.push(("objective", Rect::from_corners(corner, corner + size)));
    if shop > 0 {
        let high = SHOP_FRAME + shop as f32 * shop_row(window, shop);
        let end = window - Vec2::new(GAP, 2.0 * GAP + GUN_H);
        let size = Vec2::new(SHOP_W, high);
        v.push(("picker", Rect::from_corners(end - size, end)));
    }
    v
}

/// Where the tank is best seen in a level: between the panels.
pub fn free_in_level(window: Vec2) -> Rect {
    let left = PARTS_W + 2.0 * GAP;
    let (top, bottom) = (TOP_H + 2.0 * GAP, GUN_H + 2.0 * GAP);
    Rect::new(left, top, window.x - GAP, window.y - bottom)
}

/// The panels' places in the list of levels.
pub fn menu_places(window: Vec2) -> Vec<(&'static str, Rect)> {
    let body = TOP_H + 2.0 * GAP;
    let (right, bottom) = (window.x - GAP, window.y - GAP);
    let left = right - DETAIL_W;
    vec![
        ("title", Rect::new(GAP, GAP, GAP + TOP_LEFT_W, GAP + TOP_H)),
        (
            "buttons",
            Rect::new(right - STARS_W, GAP, right, GAP + TOP_H),
        ),
        ("levels", Rect::new(GAP, body, left - GAP, bottom)),
        ("detail", Rect::new(left, body, right, bottom)),
    ]
}

/// Size of one of `n` cards in the list of levels.
pub fn card_size(window: Vec2, n: usize) -> Vec2 {
    let all = menu_places(window)[2].1.size();
    let share = |room: f32, n: usize| ((room + CARD_GAP) / n.max(1) as f32 - CARD_GAP).floor();
    let high = share(all.y, n.div_ceil(CARDS));
    Vec2::new(share(all.x, CARDS), high.min(172.0))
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
            // (Ten is as many shells as the smallest window has room for.)
            let range = [0, 1, 2, 3, 6, 9, 10].map(|picker| places(window, picker));
            let levels = [0, 2, 8].map(|shop| level_places(window, shop));
            let others = [editor_places(window), menu_places(window)];
            for v in range.into_iter().chain(levels).chain(others) {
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

    /// Ten levels fit on the screen, each card large enough for what is on it.
    #[test]
    fn level_cards_fit() {
        for window in [MIN_WINDOW, Vec2::new(1440.0, 860.0)] {
            for n in [1, 3, 5, 10, 12] {
                let (c, all) = (card_size(window, n), menu_places(window)[2].1.size());
                let rows = n.div_ceil(CARDS) as f32;
                assert!(c.x * 3.0 + 2.0 * CARD_GAP <= all.x && c.x > 200.0);
                assert!(c.y * rows + (rows - 1.0) * CARD_GAP <= all.y && c.y > 140.0);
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
