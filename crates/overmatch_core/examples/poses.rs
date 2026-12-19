//! Where each part of each pose is, for laying out seats: `cargo run --example poses`.
use overmatch_core::crew::{Cut, DummySpec};
use overmatch_core::{GameData, V2};

fn main() {
    let data = GameData::embedded();
    for pose in ["standing", "seated", "reclined"] {
        for cut in [Cut::SideOn, Cut::FrontOn] {
            let spec = DummySpec {
                role: "gunner".into(),
                pose: pose.into(),
                cut,
                at: V2::ZERO,
            };
            let places = data.crew.posture(&spec);
            let body = data.crew.body(&spec);
            println!(
                "{pose} {cut:?}: bounds {:?}",
                data.crew.bounds(&spec, &places)
            );
            for (i, p) in body.parts() {
                let (lo, hi) = (data.crew.silhouette(&spec), ());
                let _ = (lo, hi);
                let o: Vec<V2> = p
                    .outline()
                    .into_iter()
                    .map(|q| places[i].world(q))
                    .collect();
                let (mut a, mut b) = (V2::new(1e9, 1e9), V2::new(-1e9, -1e9));
                for q in o {
                    a = V2::new(a.x.min(q.x), a.y.min(q.y));
                    b = V2::new(b.x.max(q.x), b.y.max(q.y));
                }
                println!(
                    "   {:?} {:?}: x {:.0}..{:.0} y {:.0}..{:.0}",
                    p.kind, p.side, a.x, b.x, a.y, b.y
                );
            }
        }
    }
}
