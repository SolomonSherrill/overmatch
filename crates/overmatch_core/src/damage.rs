//! What a shot has done, in a line of text: "engine destroyed, ammo rack hit, gunner
//! incapacitated". Put together from the states of modules and crew; it judges nothing itself.

use crate::dummy::CrewState;
use crate::modules::{ModuleCondition, TankState};
use crate::tank::ModuleKind;

/// `n` of something and what became of them.
fn say(out: &mut Vec<String>, n: usize, name: &str, what: &str) {
    let name = name.to_lowercase();
    match n {
        0 => {}
        1 => out.push(format!("{name} {what}")),
        _ => out.push(format!("{n} {name}s {what}")),
    }
}

/// Its barrel is cut through with most of it left. (One that is gone is destroyed.)
pub fn only_cut(t: &TankState) -> bool {
    t.barrel_cut && !t.destroyed(ModuleKind::Barrel)
}

/// The modules of all `tanks`, then the `crew` (role and state), the worst first. None if there is
/// neither.
pub fn summary<'a>(
    tanks: impl IntoIterator<Item = &'a TankState>,
    crew: &[(String, CrewState)],
) -> Option<String> {
    let tanks: Vec<&TankState> = tanks.into_iter().collect();
    if crew.is_empty() && tanks.iter().all(|t| t.modules.is_empty()) {
        return None;
    }
    let mut out = Vec::new();
    let kinds = || {
        (ModuleKind::ALL.into_iter())
            .chain(ModuleKind::GEAR)
            .chain([ModuleKind::Barrel])
    };
    let count = |kind: ModuleKind, c: ModuleCondition| {
        let all = tanks.iter().flat_map(|t| &t.modules);
        all.filter(|m| m.kind == kind && m.condition == c).count()
    };
    for kind in kinds() {
        let n = count(kind, ModuleCondition::Destroyed);
        say(&mut out, n, kind.label(), "destroyed");
    }
    // Still in some part, but no longer working: a vital part is gone. (Named.)
    for kind in kinds() {
        let mut n = 0;
        let mut names: Vec<&str> = Vec::new();
        for t in &tanks {
            let out = t.modules.iter().enumerate();
            let out = out.filter(|(_, m)| m.kind == kind && m.vital);
            for (k, _) in out.filter(|(_, m)| m.condition != ModuleCondition::Destroyed) {
                n += 1;
                names.extend(
                    t.vitals_of(k)
                        .filter(|v| !names.contains(v))
                        .collect::<Vec<_>>(),
                );
            }
        }
        // (A rack only loses rounds: it is hit, and says which.)
        let what = match kind {
            ModuleKind::AmmoRack => format!("hit ({})", names.join(" and ")),
            _ => format!("disabled ({} hit)", names.join(" and ")),
        };
        say(&mut out, n, kind.label(), &what);
    }
    let cut = tanks.iter().filter(|t| only_cut(t)).count();
    say(&mut out, cut, ModuleKind::Barrel.label(), "cut");
    for kind in kinds() {
        let barrel = kind == ModuleKind::Barrel;
        let tanks = tanks.iter().filter(|t| !(barrel && t.barrel_cut));
        let all = tanks.flat_map(|t| &t.modules);
        let hit = all.filter(|m| m.kind == kind && m.condition == ModuleCondition::Damaged);
        let hit = hit.filter(|m| !m.vital);
        let n = hit.count();
        say(&mut out, n, kind.label(), "hit");
    }
    for state in [CrewState::Incapacitated, CrewState::Wounded] {
        let mut roles: Vec<(&str, usize)> = Vec::new();
        for (role, _) in crew.iter().filter(|c| c.1 == state) {
            match roles.iter_mut().find(|r| r.0 == role) {
                Some(r) => r.1 += 1,
                None => roles.push((role, 1)),
            }
        }
        for (role, n) in roles {
            say(&mut out, n, role, state.label());
        }
    }
    Some(match out.is_empty() {
        true => "nothing inside is hit".into(),
        false => out.join(", "),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ModuleState;

    #[test]
    fn the_worst_comes_first() {
        let module = |kind, condition| ModuleState {
            kind,
            index: 0,
            lost: 0.0,
            condition,
            vital: false,
            vital_lost: 0.0,
        };
        use ModuleCondition::*;
        let mut tank = TankState {
            modules: vec![
                module(ModuleKind::Engine, Intact),
                module(ModuleKind::AmmoRack, Damaged),
                module(ModuleKind::AmmoRack, Intact),
            ],
            barrel_cut: false,
            vitals: Vec::new(),
        };
        let who = |role: &str, state| (role.to_string(), state);
        let mut crew = vec![who("Gunner", CrewState::Fine)];
        let say = |t: &TankState, c: &[_]| summary([t], c).unwrap();
        assert_eq!(say(&tank, &crew), "ammo rack hit");
        tank.modules[0].condition = Destroyed;
        crew = vec![
            who("Driver", CrewState::Wounded),
            who("Gunner", CrewState::Incapacitated),
        ];
        assert_eq!(
            say(&tank, &crew),
            "engine destroyed, ammo rack hit, gunner incapacitated, driver wounded"
        );
        tank.modules[2].condition = Damaged;
        tank.barrel_cut = true;
        assert_eq!(
            say(&tank, &[]),
            "engine destroyed, gun barrel cut, 2 ammo racks hit"
        );
        // A vital part gone: named, and not also "hit".
        let mut engine = TankState {
            modules: vec![module(ModuleKind::Engine, Damaged)],
            barrel_cut: false,
            vitals: vec![crate::modules::VitalHit {
                module: 0,
                name: "crankcase".into(),
            }],
        };
        engine.modules[0].vital = true;
        assert_eq!(say(&engine, &[]), "engine disabled (crankcase hit)");
        let hit = TankState {
            modules: vec![module(ModuleKind::Barrel, Damaged)],
            barrel_cut: false,
            vitals: Vec::new(),
        };
        let cut = TankState {
            barrel_cut: true,
            ..TankState::default()
        };
        assert_eq!(
            summary(&[hit, cut], &[]).unwrap(),
            "gun barrel cut, gun barrel hit"
        );
        let fine = [who("Gunner", CrewState::Fine)];
        assert_eq!(say(&TankState::default(), &fine), "nothing inside is hit");
        assert_eq!(summary(&[TankState::default()], &[]), None);
    }
}
