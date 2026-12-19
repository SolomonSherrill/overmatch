//! The home screen's showcase shots (assets/data/showcase.ron) still do what each is there to
//! show, at Standard: a physics change that spoils a clip fails here instead of leaving the reel
//! showing nothing.

use overmatch_core::GameData;
use overmatch_core::attack::Levels;
use overmatch_core::showcase;

#[test]
fn every_showcase_shot_still_shows_its_moment() {
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    let clips = showcase::embedded();
    assert!(clips.len() >= 5, "about five clips");
    let seen: Vec<_> = std::thread::scope(|s| {
        let runs: Vec<_> = clips
            .iter()
            .map(|c| s.spawn(|| c.run(&data, &levels)))
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let mut wrong = Vec::new();
    for (clip, seen) in clips.iter().zip(seen) {
        match seen {
            None => wrong.push(format!("{}: its level or shot is gone", clip.id)),
            Some(s) if !s.shows(clip.shows) => wrong.push(format!(
                "{}: meant to show {:?}, got {:?} (cook-off {})",
                clip.id, clip.shows, s.outcome, s.progress.cook_off
            )),
            Some(_) => {}
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Every clip names a level there is, and they show more than one kind of moment.
#[test]
fn the_showcase_names_real_levels() {
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    let clips = showcase::embedded();
    for c in &clips {
        assert!(c.level(&levels).is_some(), "{}", c.id);
        assert!(data.shell(&c.shot.shell).is_some(), "{}", c.id);
    }
    let kinds: std::collections::BTreeSet<_> =
        clips.iter().map(|c| format!("{:?}", c.shows)).collect();
    assert!(kinds.len() >= 3, "{kinds:?}");
}
