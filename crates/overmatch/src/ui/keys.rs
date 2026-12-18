//! Every key and mouse action, once: the help window and the Controls page of the settings are
//! both built from this table, so they cannot disagree. (`input::bindings` is checked against it.)

use bevy::input::keyboard::KeyCode;

/// Where a key does what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Both,
    Range,
    Level,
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
    /// As written ("F", "PgUp/PgDn", "click or drag").
    pub keys: &'static str,
    pub what: &'static str,
    /// The line of the help window it is on.
    pub line: &'static str,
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
    line: &'static str,
    group: Option<Group>,
    scope: Scope,
    codes: &'static [KeyCode],
) -> Key {
    Key {
        keys,
        what,
        line,
        group,
        scope,
        codes,
    }
}

use Group::*;
use KeyCode as K;
use Scope::*;

pub const KEYS: [Key; 47] = [
    key("F", "fire", "Fire", Some(Fire), Both, &[K::KeyF]),
    key("Tab", "shell", "Fire", Some(Fire), Both, &[K::Tab]),
    key(
        "click or drag",
        "on the tank to aim",
        "Fire",
        Some(Aim),
        Level,
        &[],
    ),
    key(
        "Up/Down",
        "for finer steps",
        "Fire",
        Some(Aim),
        Level,
        &[K::ArrowUp, K::ArrowDown],
    ),
    key(
        "Up/Down",
        "aim",
        "Fire",
        Some(Aim),
        Range,
        &[K::ArrowUp, K::ArrowDown],
    ),
    key(
        "Left/Right",
        "range",
        "Fire",
        Some(Aim),
        Range,
        &[K::ArrowLeft, K::ArrowRight],
    ),
    key(
        "PgUp/PgDn",
        "gun height",
        "Fire",
        Some(Aim),
        Both,
        &[K::PageUp, K::PageDown],
    ),
    key(
        "right-click",
        "aim through the cursor",
        "Fire",
        Some(Aim),
        Range,
        &[],
    ),
    key(
        "the shell button",
        "opens the shop: buy at any time while the budget lasts",
        "Rounds",
        None,
        Level,
        &[],
    ),
    key(
        "",
        "rounds not fired can be given back",
        "Rounds",
        None,
        Level,
        &[],
    ),
    key("", "damage stays", "Rounds", None, Level, &[]),
    key(
        "drag",
        "a material onto the range",
        "Plates",
        None,
        Range,
        &[],
    ),
    key("click", "selects, drag moves", "Plates", None, Range, &[]),
    key(
        "Q/E",
        "angle",
        "Plates",
        Some(Other),
        Range,
        &[K::KeyQ, K::KeyE],
    ),
    key(
        "W/S",
        "thickness",
        "Plates",
        Some(Other),
        Range,
        &[K::KeyW, K::KeyS],
    ),
    key(
        "A/D",
        "length",
        "Plates",
        Some(Other),
        Range,
        &[K::KeyA, K::KeyD],
    ),
    key("M", "material", "Plates", Some(Other), Range, &[K::KeyM]),
    key(
        "N",
        "new plate at the cursor",
        "Plates",
        Some(Other),
        Range,
        &[K::KeyN],
    ),
    key(
        "Del",
        "delete",
        "Plates",
        Some(Other),
        Range,
        &[K::Delete, K::Backspace],
    ),
    key("R", "repair all", "Plates", Some(Other), Range, &[K::KeyR]),
    key(
        "G",
        "damage stays",
        "Plates",
        Some(Other),
        Range,
        &[K::KeyG],
    ),
    key(
        "drag",
        "a tank onto the range: its crew comes with it",
        "Tanks",
        None,
        Range,
        &[],
    ),
    key(
        "",
        "front or side on in its panel",
        "Tanks",
        None,
        Range,
        &[],
    ),
    key("drag", "a dummy onto the range", "Crew", None, Range, &[]),
    key("", "role and pose in its panel", "Crew", None, Range, &[]),
    key("Space", "pause", "Time", Some(Time), Both, &[K::Space]),
    key(".", "next frame", "Time", Some(Time), Both, &[K::Period]),
    key("Z", "1x", "Time", Some(Time), Both, &[K::KeyZ]),
    key("X", "0.25x", "Time", Some(Time), Both, &[K::KeyX]),
    key("C", "0.05x", "Time", Some(Time), Both, &[K::KeyC]),
    key(
        "T",
        "replay the last shot",
        "Replay",
        Some(Time),
        Both,
        &[K::KeyT],
    ),
    key(
        "[ ]",
        "scrub (or drag the timeline)",
        "Replay",
        Some(Time),
        Both,
        &[K::BracketLeft, K::BracketRight],
    ),
    key(
        "Esc",
        "back to now, or close a window",
        "Replay",
        Some(Time),
        Both,
        &[K::Escape],
    ),
    key(
        "1-5",
        "Normal, Stress, Heat, Armor, Damage",
        "View",
        Some(Views),
        Both,
        &[K::Digit1, K::Digit2, K::Digit3, K::Digit4, K::Digit5],
    ),
    key(
        "L",
        "label the armor",
        "View",
        Some(Views),
        Both,
        &[K::KeyL],
    ),
    key("P", "palette", "View", Some(Views), Both, &[K::KeyP]),
    key("B", "display pixels", "View", Some(Views), Both, &[K::KeyB]),
    key(
        "K",
        "snap moving chunks",
        "View",
        Some(Views),
        Range,
        &[K::KeyK],
    ),
    key("wheel or pinch", "zoom", "Camera", Some(Views), Both, &[]),
    key(
        "middle-drag or two fingers",
        "pan",
        "Camera",
        Some(Views),
        Both,
        &[],
    ),
    key(
        "Home",
        "whole view",
        "Camera",
        Some(Views),
        Both,
        &[K::Home],
    ),
    key(
        "F7",
        "follow the shell",
        "Camera",
        Some(Views),
        Both,
        &[K::F7],
    ),
    key(
        "H",
        "hide the panels",
        "Other",
        Some(Other),
        Both,
        &[K::KeyH],
    ),
    key(
        "V",
        "cell size (starts the level or shot again)",
        "Other",
        Some(Other),
        Both,
        &[K::KeyV],
    ),
    key(
        "F3 F6 F8",
        "performance, shake, automatic replay",
        "Other",
        Some(Other),
        Both,
        &[K::F3, K::F6, K::F8],
    ),
    key(
        "F9",
        "prediction on or off",
        "Other",
        Some(Other),
        Both,
        &[K::F9],
    ),
    key("O", "debug", "Other", Some(Other), Range, &[K::KeyO]),
];

/// Shift does the same the other way, or in finer steps.
pub const SHIFT: &str = "Shift: the other way, or finer steps";

fn shown(k: &Key, level: bool) -> bool {
    match k.scope {
        Scope::Both => true,
        Scope::Range => !level,
        Scope::Level => level,
    }
}

fn said(k: &Key) -> String {
    match k.keys {
        "" => k.what.to_string(),
        keys => format!("{keys} {}", k.what),
    }
}

/// The help window: its lines in order, each with what is on it.
pub fn help(level: bool) -> Vec<(&'static str, String)> {
    let mut lines: Vec<(&'static str, Vec<String>)> = Vec::new();
    for k in KEYS.iter().filter(|k| shown(k, level)) {
        match lines.iter_mut().find(|l| l.0 == k.line) {
            Some(l) => l.1.push(said(k)),
            None => lines.push((k.line, vec![said(k)])),
        }
    }
    if let Some(other) = lines.iter_mut().find(|l| l.0 == "Other") {
        other.1.push(SHIFT.into());
    }
    lines.into_iter().map(|(n, l)| (n, l.join("   "))).collect()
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
            assert!(help(level).iter().all(|l| !l.1.is_empty()));
            assert!(controls(level).iter().all(|c| !c.2.is_empty()));
        }
    }
}
