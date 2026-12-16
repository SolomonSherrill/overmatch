//! A hash of everything in the sim, for determinism and replay checks.
//!
//! Every field of `Sim` and `Grid` is named here without `..`, so a new one does not
//! compile until someone decides whether it is state. Whatever is not a large array is
//! hashed through its `Debug` text, which prints floats exactly and includes every field of
//! bodies, particles, events and the report.

use crate::grid::Grid;
use crate::hash::Fnv;
use crate::sim::Sim;
use std::fmt::Write;

impl Sim {
    /// Hash of the full sim state. Two sims with the same hash go on identically.
    pub fn state_hash(&self) -> u64 {
        let Sim {
            data,
            params,
            resolution,
            cell_mm,
            grid,
            bodies,
            debris,
            rng,
            seed,
            time,
            steps,
            plates,
            shapes,
            report,
            dt_fine,
            last_dt,
            last_fire,
            shot_dir,
            debris_acc,
            thermal_acc,
            removed_since_islands,
            steps_since_islands,
            fired,
            post_decision_steps,
            cell_updates,
            diag,
            stress_source,
            events,
            spall_this_step,
            shed,
            next_body,
            crew,
            // Derived from `data` and `params`.
            props: _,
            // Scratch space, rebuilt by whoever uses it.
            fresh_holes: _,
            scratch_f: _,
            scratch_u: _,
            coef: _,
            contacts: _,
        } = self;
        let mut h = Fnv::default();
        hash_grid(&mut h, grid);
        let mut text = |x: &dyn std::fmt::Debug| write!(h, "{x:?};").expect("hashing cannot fail");
        text(&(data, params, resolution, cell_mm, seed));
        text(&(time, steps, rng, plates, shapes, report));
        text(&(
            dt_fine,
            last_dt,
            last_fire,
            shot_dir,
            debris_acc,
            thermal_acc,
        ));
        text(&(removed_since_islands, steps_since_islands, fired));
        text(&(post_decision_steps, cell_updates, diag, stress_source));
        text(&(events, spall_this_step, shed, next_body));
        text(&(bodies, debris, crew));
        h.finish()
    }
}

fn hash_grid(h: &mut Fnv, g: &Grid) {
    let Grid {
        w,
        h: rows,
        cell_mm,
        mat,
        owner,
        cover,
        integ,
        nx,
        ny,
        p,
        vx,
        vy,
        disp_x,
        disp_y,
        strain,
        eat,
        crush,
        temp,
        chunks_w,
        chunks_h,
        chunk_active,
        chunk_hot,
        chunk_version,
    } = g;
    for n in [*w, *rows, *chunks_w, *chunks_h] {
        h.u64(n as u64);
    }
    h.f32(*cell_mm);
    h.bytes(mat);
    for &o in owner {
        h.bytes(&o.to_le_bytes());
    }
    let fields: [&[f32]; 8] = [integ, p, vx, vy, disp_x, disp_y, strain, cover];
    for f in fields.into_iter().chain([&nx[..], ny, eat, crush, temp]) {
        h.f32s(f);
    }
    for &c in chunk_active.iter().chain(chunk_hot) {
        h.bytes(&[c as u8]);
    }
    for &v in chunk_version {
        h.u64(v as u64);
    }
}

#[cfg(test)]
mod tests {
    use crate::scenario::{ScenarioSpec, run_with};
    use crate::{GameData, Resolution, Sim, SimParams};

    /// A change anywhere in the state changes the hash, including in what the outcome
    /// numbers do not show.
    #[test]
    fn any_change_of_state_changes_the_hash() {
        let spec =
            ScenarioSpec::single_plate(Resolution { cell_mm: 8.0 }, "rha", 60.0, 20.0, "ap", 760.0);
        let (_, sim) = run_with(&GameData::embedded(), &SimParams::default(), &spec);
        let k = (0..sim.grid.mat.len()).find(|&k| sim.grid.mat[k] != 0);
        let k = k.unwrap();
        let h0 = sim.state_hash();
        assert_eq!(h0, sim.clone().state_hash());
        type Edit = fn(&mut Sim, usize);
        let edits: [(&str, Edit); 9] = [
            ("cell owner", |s, k| s.grid.owner[k] += 1),
            ("cell being eaten", |s, k| s.grid.eat[k] += 1e-6),
            ("surface normal", |s, k| s.grid.nx[k] += 1e-6),
            ("chunk flag", |s, _| s.grid.chunk_hot[0] ^= true),
            ("particle mass", |s, _| s.debris[0].mass *= 1.000001),
            ("particle path", |s, _| s.debris[0].leave_dist *= 1.0001),
            ("body touch time", |s, _| s.bodies[0].touch_time += 1e-12),
            ("random numbers", |s, _| {
                let _ = s.rng.f32();
            }),
            ("thermal clock", |s, _| s.thermal_acc += 1e-12),
        ];
        for (what, edit) in edits {
            let mut s = sim.clone();
            edit(&mut s, k);
            assert_ne!(h0, s.state_hash(), "{what} is not in the hash");
        }
    }
}
