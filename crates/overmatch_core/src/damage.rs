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
    let kinds = || ModuleKind::ALL.into_iter().chain([ModuleKind::Barrel]);
    let count = |kind: ModuleKind, c: ModuleCondition| {
        let all = tanks.iter().flat_map(|t| &t.modules);
        all.filter(|m| m.kind == kind && m.condition == c).count()
    };
    for kind in kinds() {
        let n = count(kind, ModuleCondition::Destroyed);
        say(&mut out, n, kind.label(), "destroyed");
    }
    let cut = tanks.iter().filter(|t| only_cut(t)).count();
    say(&mut out, cut, ModuleKind::Barrel.label(), "cut");
    for kind in kinds() {
        let barrel = kind == ModuleKind::Barrel;
        let tanks = tanks.iter().filter(|t| !(barrel && t.barrel_cut));
        let all = tanks.flat_map(|t| &t.modules);
        let hit = all.filter(|m| m.kind == kind && m.condition == ModuleCondition::Damaged);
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
        };
        use ModuleCondition::*;
        let mut tank = TankState {
            modules: vec![
                module(ModuleKind::Engine, Intact),
                module(ModuleKind::AmmoRack, Damaged),
                module(ModuleKind::AmmoRack, Intact),
            ],
            barrel_cut: false,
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
        let hit = TankState {
            modules: vec![module(ModuleKind::Barrel, Damaged)],
            barrel_cut: false,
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
