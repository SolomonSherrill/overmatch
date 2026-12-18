//! Saved test-range setups: everything one shot depends on (plates, shell, how it is
//! fired, seed, sim resolution) as a RON file. The same file gives the same result.
//!
//! The core only turns text into setups and back; reading files is up to the caller.

use crate::data::GameData;
use crate::geom::V2;
use crate::gun::Gun;
use crate::params::{Resolution, SimParams};
use crate::range::RangeSetup;
use crate::session::Session;
use crate::sim::{FireCommand, Sim};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSetup {
    pub name: String,
    /// Plates and sim resolution.
    pub range: RangeSetup,
    pub shell: String,
    pub fire: Fire,
    pub seed: u64,
}

/// How the shell is fired.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Fire {
    /// From the test range's gun, with drag and drop on the way.
    Gun(Gun),
    /// Straight at a point, at a given impact velocity.
    Direct(DirectShot),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectShot {
    /// Impact velocity, m/s.
    pub velocity: f64,
    /// Direction of travel, degrees (0 = toward +x).
    #[serde(default)]
    pub direction_deg: f64,
    /// Yaw of the shell axis relative to its velocity, degrees.
    #[serde(default)]
    pub yaw_deg: f64,
    /// Point the shell is aimed at, mm.
    pub aim: V2,
}

impl DirectShot {
    pub fn fire_command(&self, shell: &str) -> FireCommand {
        let d = V2::from_angle(self.direction_deg.to_radians());
        FireCommand {
            shell: shell.to_string(),
            pos_mm: self.aim - d * 480.0,
            vel: d * self.velocity,
            yaw_deg: self.yaw_deg,
        }
    }
}

impl SavedSetup {
    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }

    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .expect("a setup is plain data")
    }

    /// The setup as the game opens it. A cell size that is not offered (as 8 mm no longer is) becomes the
    /// default one; then it is another shot than the one that was saved, and there is a note to say so.
    pub fn opened(mut self) -> (Self, Option<String>) {
        let (was, now) = (self.range.resolution, Resolution::DEFAULT);
        let sane = was.cell_mm.is_finite() && was.cell_mm > 0.0;
        // (What is no size at all is an error when it is started.)
        if !sane || Resolution::PRESETS.iter().any(|p| p.1 == was.cell_mm) {
            return (self, None);
        }
        self.range.resolution = now;
        let note = format!(
            "saved at {} mm cells, which are not offered: re-run at {} mm, so it may go differently",
            was.cell_mm, now.cell_mm
        );
        (self, Some(note))
    }

    /// Build the range and fire the shot. Errors if the setup does not fit the data
    /// (unknown material or shell) or the gun misses the window.
    pub fn start(&self, data: &GameData, params: SimParams) -> Result<Sim, String> {
        self.session(data, params).map(|s| s.sim)
    }

    /// The same, with the log of inputs to run it again.
    pub fn session(&self, data: &GameData, params: SimParams) -> Result<Session, String> {
        let cell = self.range.resolution.cell_mm;
        if !(cell.is_finite() && cell > 0.0) {
            return Err(format!("cell size must be positive, not {cell} mm"));
        }
        for p in &self.range.plates {
            if data.material_id(&p.material).is_none() {
                return Err(format!("unknown material {}", p.material));
            }
        }
        for t in &self.range.tanks {
            if data.tank(&t.tank).is_none() {
                return Err(format!("unknown tank {}", t.tank));
            }
        }
        for t in &self.range.terrain {
            t.validate(data)?;
        }
        for d in &self.range.dummies {
            if data.crew.role(&d.role).is_none() {
                return Err(format!("unknown role {}", d.role));
            }
            if data.crew.pose(&d.pose).is_none() {
                return Err(format!("unknown pose {}", d.pose));
            }
        }
        let shell = data
            .shell(&self.shell)
            .ok_or_else(|| format!("unknown shell {}", self.shell))?;
        let cmd = match &self.fire {
            Fire::Direct(d) => d.fire_command(&self.shell),
            Fire::Gun(g) => g
                .fire_command(shell, params.window_h_mm as f64, cell as f64)
                .ok_or("the trajectory misses the window")?,
        };
        let mut session = Session::new(data, params, &self.range, self.seed);
        session.fire(&cmd);
        Ok(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{ScenarioSpec, finish, run_with};

    fn setup(fire: Fire) -> SavedSetup {
        SavedSetup {
            name: "test".into(),
            range: RangeSetup::single_plate(Resolution { cell_mm: 4.0 }, "rha", 60.0, 30.0),
            shell: "ap".into(),
            fire,
            seed: 7,
        }
    }

    fn gun(data: &GameData) -> Gun {
        let mut g = Gun {
            range_m: 730.0,
            height_m: 1.3,
            aim_mm: 431.0,
            aim_x_mm: 777.0,
            elevation_deg: 0.0,
        };
        g.solve_aim(data.shell("ap").unwrap());
        g
    }

    /// Saving and loading changes nothing about the shot, whichever way it is fired.
    #[test]
    fn a_saved_setup_replays_exactly() {
        let data = GameData::embedded();
        let direct = DirectShot {
            velocity: 761.3,
            direction_deg: 0.7,
            yaw_deg: -0.3,
            aim: V2::new(800.0, 447.1),
        };
        for fire in [Fire::Direct(direct), Fire::Gun(gun(&data))] {
            let a = setup(fire);
            let b = SavedSetup::from_ron(&a.to_ron()).unwrap();
            assert_eq!(a, b);
            let run = |s: &SavedSetup| {
                let mut sim = s.start(&data, SimParams::default()).unwrap();
                finish(&mut sim, 1e-4);
                assert!(sim.report.first_contact_s.is_some());
                sim.state_hash()
            };
            assert_eq!(run(&a), run(&b));
        }
    }

    /// A setup from when 8 mm cells were offered is fired at 4 mm, and says so. Others open as they are.
    #[test]
    fn a_setup_saved_at_8_mm_opens_at_4_mm_with_a_note() {
        let data = GameData::embedded();
        let saved = setup(Fire::Gun(gun(&data)));
        let text = saved.to_ron();
        let old = text.replace("cell_mm: 4.0", "cell_mm: 8.0");
        assert_ne!(old, text);
        let (now, note) = SavedSetup::from_ron(&old).unwrap().opened();
        assert_eq!(now, saved);
        let note = note.expect("it is not the shot that was saved");
        assert!(note.contains("8 mm") && note.contains("4 mm"), "{note}");
        assert!(now.start(&data, SimParams::default()).is_ok());
        for (_, cell_mm) in Resolution::PRESETS {
            let mut s = saved.clone();
            s.range.resolution = Resolution { cell_mm };
            assert_eq!(s.clone().opened(), (s, None));
        }
    }

    /// A crew is seen the way its tank is, also in files that do not say so.
    #[test]
    fn a_crew_is_cut_as_its_tank_is() {
        use crate::crew::Cut;
        let text = include_str!("../examples/setups/mule_side.ron");
        let new = SavedSetup::from_ron(text).unwrap();
        let old = text.replace("cut: FrontOn, ", "");
        assert!(old != text && SavedSetup::from_ron(&old) == Ok(new.clone()));
        assert!(new.range.dummies.iter().all(|d| d.cut == Cut::FrontOn));
        let front = old.replace("facing: Side", "facing: Front");
        let front = SavedSetup::from_ron(&front).unwrap();
        assert!(front.range.dummies.iter().all(|d| d.cut == Cut::SideOn));
    }

    #[test]
    fn a_direct_setup_is_the_same_shot_as_a_scenario() {
        let data = GameData::embedded();
        let mut spec =
            ScenarioSpec::single_plate(Resolution { cell_mm: 4.0 }, "rha", 60.0, 30.0, "ap", 760.0);
        spec.seed = 7;
        let saved = setup(Fire::Direct(DirectShot {
            velocity: 760.0,
            direction_deg: 0.0,
            yaw_deg: 0.0,
            aim: spec.aim,
        }));
        let mut sim = saved.start(&data, SimParams::default()).unwrap();
        finish(&mut sim, 0.0);
        let (_, other) = run_with(&data, &SimParams::default(), &spec);
        assert_eq!(sim.state_hash(), other.state_hash());
    }

    #[test]
    fn setups_that_do_not_fit_the_data_are_errors() {
        let data = GameData::embedded();
        let good = setup(Fire::Gun(gun(&data)));
        let start = |s: &SavedSetup| s.start(&data, SimParams::default()).map(|_| ());
        assert_eq!(start(&good), Ok(()));
        let mut s = good.clone();
        s.range.plates[0].material = "cheese".into();
        assert!(start(&s).unwrap_err().contains("cheese"));
        let mut s = good.clone();
        s.shell = "pea".into();
        assert!(start(&s).unwrap_err().contains("pea"));
        let mut s = good.clone();
        s.range.resolution.cell_mm = 0.0;
        assert!(start(&s).is_err());
        let mut s = good.clone();
        s.fire = Fire::Gun(Gun {
            elevation_deg: 10.0,
            ..gun(&data)
        });
        assert!(start(&s).unwrap_err().contains("misses"));
        assert!(SavedSetup::from_ron(&good.to_ron().replace("seed", "sead")).is_err());
    }
}
