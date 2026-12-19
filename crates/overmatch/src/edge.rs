//! The edge marker, where the shot enters the world: a pixel-art chevron on the line, and below it,
//! standing on the ground, a range post with the range painted on its sign. Whole blocks on the
//! screen's pixel grid, as the aim marker (`aim`); the numbers themselves live in the firing panel.

use bevy::prelude::*;

/// What a block of the marker is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bit {
    /// The drop shadow, one block lower.
    Shadow,
    Chevron,
    Post,
    /// The sign's frame, its face and the figures on it.
    Frame,
    Face,
    Figure,
}

/// Figures 3 blocks wide, 5 high, top row first ('m' is 5 wide).
fn glyph(c: char) -> &'static [&'static str] {
    match c {
        '0' => &["###", "#.#", "#.#", "#.#", "###"],
        '1' => &[".#.", "##.", ".#.", ".#.", "###"],
        '2' => &["###", "..#", "###", "#..", "###"],
        '3' => &["###", "..#", ".##", "..#", "###"],
        '4' => &["#.#", "#.#", "###", "..#", "..#"],
        '5' => &["###", "#..", "###", "..#", "###"],
        '6' => &["###", "#..", "###", "#.#", "###"],
        '7' => &["###", "..#", ".#.", ".#.", ".#."],
        '8' => &["###", "#.#", "###", "#.#", "###"],
        '9' => &["###", "#.#", "###", "..#", "###"],
        'm' => &[".....", ".....", "##.#.", "#.#.#", "#.#.#"],
        _ => &["..", "..", "..", "..", ".."],
    }
}

/// The blocks of `text` with its lower left corner at the origin, one block between figures.
pub fn figures(text: &str) -> (Vec<IVec2>, i32) {
    let mut out = Vec::new();
    let mut x = 0;
    for c in text.chars() {
        let rows = glyph(c);
        let w = rows[0].len() as i32;
        for (r, row) in rows.iter().enumerate() {
            for (k, b) in row.bytes().enumerate() {
                if b == b'#' {
                    out.push(IVec2::new(x + k as i32, 4 - r as i32));
                }
            }
        }
        x += w + 1;
    }
    (out, (x - 1).max(0))
}

/// The chevron's blocks for a shot going `way`, its point at the origin: two arms three blocks
/// long, each two blocks thick, snapped to the grid in any direction.
pub fn chevron(way: Vec2) -> Vec<IVec2> {
    let way = way.normalize_or(Vec2::X);
    let side = way.perp();
    let mut out: Vec<IVec2> = Vec::new();
    for k in 0..4 {
        for s in [-1.0, 1.0] {
            for back in [0.0, 1.0] {
                let p = way * -(k as f32 + back) + side * (s * k as f32);
                let b = p.round().as_ivec2();
                if !out.contains(&b) {
                    out.push(b);
                }
            }
        }
    }
    out
}

/// Blocks between the chevron and the top of the sign.
const UNDER: i32 = 4;

/// The whole edge marker in blocks: the chevron with its point at `entry`, and the post under it
/// from `ground` (block rows) up to its sign saying `label`. The shadow first.
pub fn layout(entry: IVec2, way: Vec2, ground: i32, label: &str) -> Vec<(IVec2, Bit)> {
    let (text, text_w) = figures(label);
    let (sign_w, sign_h) = (text_w + 4, 9);
    // (Under the chevron, as high as there is room for; never into the ground.)
    let top = (entry.y - UNDER).max(ground + 3 + sign_h);
    let (left, bottom) = (entry.x - sign_w / 2, top - sign_h + 1);
    let mut lit: Vec<(IVec2, Bit)> = Vec::new();
    for c in chevron(way) {
        lit.push((entry + c, Bit::Chevron));
    }
    // The post: two blocks wide, from the ground to the sign.
    for y in ground..bottom {
        for x in [entry.x - 1, entry.x] {
            lit.push((IVec2::new(x, y), Bit::Post));
        }
    }
    for y in bottom..=top {
        for x in left..left + sign_w {
            let edge = y == bottom || y == top || x == left || x == left + sign_w - 1;
            lit.push((IVec2::new(x, y), if edge { Bit::Frame } else { Bit::Face }));
        }
    }
    let at = IVec2::new(left + 2, bottom + 2);
    let figures: Vec<IVec2> = text.into_iter().map(|b| at + b).collect();
    lit.retain(|(b, _)| !figures.contains(b));
    lit.extend(figures.into_iter().map(|b| (b, Bit::Figure)));
    let mut out: Vec<(IVec2, Bit)> = lit
        .iter()
        .filter(|(b, bit)| *bit != Bit::Post || b.y > ground)
        .map(|&(b, _)| (b - IVec2::Y, Bit::Shadow))
        .collect();
    out.extend(lit);
    out
}

/// The sign's words: the range, as painted.
pub fn label(range_m: f64) -> String {
    format!("{:.0} m", range_m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chevron_points_along_the_shot_in_whole_blocks() {
        let c = chevron(Vec2::X);
        assert!(c.contains(&IVec2::ZERO));
        // Its arms go back and out on both sides.
        assert!(c.contains(&IVec2::new(-3, 3)) && c.contains(&IVec2::new(-3, -3)));
        assert!(c.iter().all(|b| b.x <= 0));
        // A falling shot: still whole blocks, the point still first along the way.
        let way = Vec2::new(1.0, -0.2).normalize();
        let c = chevron(way);
        let first = c
            .iter()
            .map(|b| b.as_vec2().dot(way))
            .fold(f32::MIN, f32::max);
        assert_eq!(first, 0.0);
    }

    #[test]
    fn the_post_stands_on_the_ground_under_the_chevron_with_its_range() {
        let blocks = layout(IVec2::new(10, 40), Vec2::X, 0, &label(500.0));
        let of = |bit: Bit| blocks.iter().filter(move |b| b.1 == bit).map(|b| b.0);
        // From the ground up, under the point of the chevron.
        assert_eq!(of(Bit::Post).map(|b| b.y).min(), Some(0));
        assert!(of(Bit::Post).all(|b| (b.x - 10).abs() <= 1));
        // The sign lies below the chevron, and says the range.
        let sign_top = of(Bit::Frame).map(|b| b.y).max().unwrap();
        assert!(sign_top < of(Bit::Chevron).map(|b| b.y).min().unwrap());
        let (text, _) = figures("500 m");
        assert_eq!(of(Bit::Figure).count(), text.len());
        // Every lit block has its shadow one lower (but the foot of the post).
        let lit = blocks.iter().filter(|b| b.1 != Bit::Shadow).count();
        let shadows = of(Bit::Shadow).count();
        assert_eq!(shadows, lit - 2);
        // Low down there is still room for the sign above the ground.
        let low = layout(IVec2::new(10, 3), Vec2::X, 0, "500 m");
        assert!(low.iter().all(|b| b.0.y >= -1));
    }
}
