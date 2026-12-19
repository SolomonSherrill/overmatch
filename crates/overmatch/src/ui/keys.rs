//! Every key and mouse action, once: the key overlay (? or F1) and the Controls page of the
//! settings are both built from this table, so they cannot disagree. (`input::bindings` is checked against it.)

use bevy::input::keyboard::KeyCode;

/// Where a key does what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Both,
    Range,
    Level,
    /// The main menu and the campaign map.
    Menus,
}

/// The groups of the Controls page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Fire,
    Aim,
    Views,
    Time,
    Other,
}

impl Group {
    pub const ALL: [Group; 5] = [
        Group::Fire,
        Group::Aim,
        Group::Views,
        Group::Time,
        Group::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Fire => "Fire and shells",
            Group::Aim => "Aim",
            Group::Views => "Views",
            Group::Time => "Time",
            Group::Other => "Other",
        }
    }
}

pub struct Key {
    /// As written ("F", "Left/Right", "click or drag").
    pub keys: &'static str,
    pub what: &'static str,
    /// Its group on the Controls page; none if it is no key (dragging something onto the range).
    pub group: Option<Group>,
    pub scope: Scope,
    /// The keys themselves. (Read by the test that holds them against the keys the game reads.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub codes: &'static [KeyCode],
}

const fn key(
    keys: &'static str,
    what: &'static str,
    group: Option<Group>,
    scope: Scope,
    codes: &'static [KeyCode],
) -> Key {
    Key {
        keys,
        what,
        group,
        scope,
        codes,
    }
}

use Group::*;
use KeyCode as K;
use Scope::*;

pub const KEYS: [Key; 59] = [
    key("F", "fire", Some(Fire), Both, &[K::KeyF]),
    key("Tab", "next shell", Some(Fire), Both, &[K::Tab]),
    key("Shift+Tab", "previous shell", Some(Fire), Both, &[K::Tab]),
    key("B", "open the shop", Some(Fire), Level, &[K::KeyB]),
    key("click or drag", "on the tank to aim", Some(Aim), Level, &[]),
    key(
        "Up/Down",
        "for finer steps",
        Some(Aim),
        Level,
        &[K::ArrowUp, K::ArrowDown],
    ),
    key(
        "Up/Down",
        "aim",
        Some(Aim),
        Range,
        &[K::ArrowUp, K::ArrowDown],
    ),
    key(
        "Left/Right",
        "range",
        Some(Aim),
        Range,
        &[K::ArrowLeft, K::ArrowRight],
    ),
    key(
        "right-click",
        "aim through the cursor",
        Some(Aim),
        Range,
        &[],
    ),
    key(
        "the shell button",
        "opens the shop: buy at any time while the budget lasts",
        None,
        Level,
        &[],
    ),
    key("", "rounds not fired can be given back", None, Level, &[]),
    key("", "damage stays", None, Level, &[]),
    key("drag", "a material onto the range", None, Range, &[]),
    key("click", "selects, drag moves", None, Range, &[]),
    key("Q/E", "angle", Some(Other), Range, &[K::KeyQ, K::KeyE]),
    key("W/S", "thickness", Some(Other), Range, &[K::KeyW, K::KeyS]),
    key("A/D", "length", Some(Other), Range, &[K::KeyA, K::KeyD]),
    key("M", "material", Some(Other), Range, &[K::KeyM]),
    key(
        "N",
        "new plate at the cursor",
        Some(Other),
        Range,
        &[K::KeyN],
    ),
    key(
        "Del",
        "delete",
        Some(Other),
        Range,
        &[K::Delete, K::Backspace],
    ),
    key("R", "repair all", Some(Other), Range, &[K::KeyR]),
    key(
        "R",
        "start the level again (R again or Enter)",
        Some(Other),
        Level,
        &[K::KeyR, K::Enter],
    ),
    key(
        "Enter",
        "next level, or Retry after a fail (end screen)",
        Some(Other),
        Level,
        &[K::Enter],
    ),
    key("R", "retry (end screen)", Some(Other), Level, &[K::KeyR]),
    key(
        "Esc",
        "level select (end screen)",
        Some(Other),
        Level,
        &[K::Escape],
    ),
    key("G", "damage stays", Some(Other), Range, &[K::KeyG]),
    key(
        "drag",
        "a tank onto the range: its crew comes with it",
        None,
        Range,
        &[],
    ),
    key("", "front or side on in its panel", None, Range, &[]),
    key("drag", "a dummy onto the range", None, Range, &[]),
    key("", "role and pose in its panel", None, Range, &[]),
    key("Space", "pause", Some(Time), Both, &[K::Space]),
    key(".", "next frame", Some(Time), Both, &[K::Period]),
    key(
        "Z",
        "1x; after the hit, normal speed until the shot ends",
        Some(Time),
        Both,
        &[K::KeyZ],
    ),
    key("X", "0.25x", Some(Time), Both, &[K::KeyX]),
    key("C", "0.05x", Some(Time), Both, &[K::KeyC]),
    key("T", "replay the last shot", Some(Time), Both, &[K::KeyT]),
    key(
        "[ ]",
        "scrub (or drag the timeline)",
        Some(Time),
        Both,
        &[K::BracketLeft, K::BracketRight],
    ),
    key(
        "Esc",
        "back to now while scrubbing; otherwise the pause menu, or close a window",
        Some(Time),
        Both,
        &[K::Escape],
    ),
    key(
        "1-5",
        "Normal, Stress, Heat, Armor, Damage",
        Some(Views),
        Both,
        &[K::Digit1, K::Digit2, K::Digit3, K::Digit4, K::Digit5],
    ),
    key("L", "label the armor", Some(Views), Both, &[K::KeyL]),
    key("P", "palette", Some(Views), Both, &[K::KeyP]),
    key("B", "display pixels", Some(Views), Range, &[K::KeyB]),
    key("K", "snap moving chunks", Some(Views), Range, &[K::KeyK]),
    key("wheel or pinch", "zoom", Some(Views), Both, &[]),
    key(
        "+/-",
        "zoom",
        Some(Views),
        Both,
        &[K::Equal, K::Minus, K::NumpadAdd, K::NumpadSubtract],
    ),
    key(
        "W/A/S/D",
        "pan",
        Some(Views),
        Level,
        &[K::KeyW, K::KeyA, K::KeyS, K::KeyD],
    ),
    key("middle-drag or two fingers", "pan", Some(Views), Both, &[]),
    key("Home", "whole view", Some(Views), Both, &[K::Home]),
    key("F7", "follow the shell", Some(Views), Both, &[K::F7]),
    key("H", "hide the panels", Some(Other), Both, &[K::KeyH]),
    key(
        "V",
        "cell size (starts the level or shot again)",
        Some(Other),
        Both,
        &[K::KeyV],
    ),
    key(
        "F3 F6 F8",
        "performance, shake, automatic replay",
        Some(Other),
        Both,
        &[K::F3, K::F6, K::F8],
    ),
    key("F9", "prediction on or off", Some(Other), Both, &[K::F9]),
    key(
        "? or F1",
        "every key",
        Some(Other),
        Both,
        &[K::Slash, K::F1],
    ),
    key("F12", "save a screenshot", Some(Other), Both, &[K::F12]),
    key("O", "debug", Some(Other), Range, &[K::KeyO]),
    key(
        "Left/Right",
        "scroll the road",
        Some(Other),
        Menus,
        &[K::ArrowLeft, K::ArrowRight],
    ),
    key("drag or wheel", "scroll the road", None, Menus, &[]),
    key(
        "Right",
        "next clip behind the main menu",
        Some(Other),
        Menus,
        &[K::ArrowRight],
    ),
];

/// Shift does the same the other way, or in finer steps.
pub const SHIFT: &str = "Shift: the other way, or finer steps";

fn shown(k: &Key, level: bool) -> bool {
    match k.scope {
        Scope::Both => true,
        Scope::Range => !level,
        Scope::Level => level,
        Scope::Menus => false,
    }
}

fn said(k: &Key) -> String {
    match k.keys {
        "" => k.what.to_string(),
        keys => format!("{keys} {}", k.what),
    }
}

/// Where a key works, said on keys that do nothing here.
fn elsewhere(k: &Key, level: bool) -> Option<&'static str> {
    match k.scope {
        _ if shown(k, level) => None,
        Scope::Range => Some("test range"),
        Scope::Level => Some("levels"),
        Scope::Menus => Some("the menus"),
        Scope::Both => None,
    }
}

/// One line of the key overlay.
pub struct Line {
    pub keys: &'static str,
    pub what: &'static str,
    /// Where it works, if not here: the line is dimmed and tagged so.
    pub elsewhere: Option<&'static str>,
}

/// The key overlay (? or F1): every key and mouse action of the table, by group (what is no key
/// last, as "Mouse"), those that only work elsewhere tagged where.
pub fn overlay(level: bool) -> Vec<(&'static str, Vec<Line>)> {
    let line = |k: &Key| Line {
        keys: k.keys,
        what: k.what,
        elsewhere: elsewhere(k, level),
    };
    let mut out: Vec<(&'static str, Vec<Line>)> = Group::ALL
        .into_iter()
        .map(|g| {
            let mine = KEYS.iter().filter(|k| k.group == Some(g));
            (g.label(), mine.map(line).collect())
        })
        .collect();
    let mouse = KEYS
        .iter()
        .filter(|k| k.group.is_none() && !k.keys.is_empty());
    out.push(("Mouse", mouse.map(line).collect()));
    out
}

/// The Controls page: per group, what its keys do and the keys (each once).
pub fn controls(level: bool) -> Vec<(Group, String, Vec<&'static str>)> {
    Group::ALL
        .into_iter()
        .map(|g| {
            let mine = || {
                KEYS.iter()
                    .filter(move |k| k.group == Some(g) && shown(k, level))
            };
            let what: Vec<String> = mine().map(said).collect();
            let mut keys: Vec<&'static str> = Vec::new();
            for k in mine() {
                if !keys.contains(&k.keys) {
                    keys.push(k.keys);
                }
            }
            (g, what.join("; "), keys)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key the game listens to is in the table, and the table names no key it does not.
    #[test]
    fn the_table_has_every_key() {
        let listened = crate::input::bindings();
        for code in &listened {
            assert!(
                KEYS.iter().any(|k| k.codes.contains(code)),
                "{code:?} does something but is not in the table"
            );
        }
        for k in &KEYS {
            for code in k.codes {
                assert!(
                    listened.contains(code),
                    "{code:?} ({}) does nothing",
                    k.keys
                );
            }
        }
        for level in [false, true] {
            assert!(overlay(level).iter().all(|l| !l.1.is_empty()));
            assert!(controls(level).iter().all(|c| !c.2.is_empty()));
        }
    }

    /// The overlay lists every key of the table; those that work only elsewhere say where.
    #[test]
    fn the_overlay_has_every_key_and_says_where_it_works() {
        for level in [false, true] {
            let all = overlay(level);
            let listed: usize = all.iter().map(|g| g.1.len()).sum();
            let keys = KEYS.iter().filter(|k| !k.keys.is_empty()).count();
            assert_eq!(listed, keys);
            let tagged = all
                .iter()
                .flat_map(|g| &g.1)
                .filter(|l| l.elsewhere.is_some());
            let other = if level { "test range" } else { "levels" };
            assert!(tagged.clone().count() > 0);
            let right = |e: Option<&str>| e == Some(other) || e == Some("the menus");
            assert!(tagged.clone().all(|l| right(l.elsewhere)));
        }
        let level = overlay(true);
        let pan = level
            .iter()
            .flat_map(|g| &g.1)
            .find(|l| l.keys == "W/A/S/D");
        assert!(pan.is_some_and(|l| l.elsewhere.is_none()));
    }
}
