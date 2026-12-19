//! A hash of everything in the sim, for determinism and replay checks.
//!
//! Every field of `Sim` and `Grid` is named here without `..`, so a new one does not
//! compile until someone decides whether it is state. Whatever is not a large array is
//! hashed through its `Debug` text, which prints floats exactly and includes every field of
//! bodies, particles, events and the report.

use crate::dummy::Crew;
use crate::grid::{CHUNK, Grid};
use crate::hash::Fnv;
use crate::plane::{Plane, Value};
use crate::sim::Sim;
use std::fmt::Write;

impl Sim {
    /// Hash of the full sim state. Two sims with the same hash go on identically.
    pub fn state_hash(&self) -> u64 {
        let mut h = Fnv::default();
        h.u64(self.result_hash());
        for &v in &self.grid.chunk_version {
            h.u64(v as u64);
        }
        write!(h, "{:?}{}", self.grid.disturbed, self.grid.reshaped).expect("hashing cannot fail");
        // (With the data goes the crew's definition.)
        let given = (&self.data, &self.params, self.resolution, self.seed);
        let placed = (&self.plates, &self.shapes, &self.tanks);
        let measured = (self.cell_updates, self.diag);
        write!(h, "{given:?};{placed:?};{measured:?}").expect("hashing cannot fail");
        // (A range without terrain hashes as before there was any.)
        if !self.terrain.is_empty() {
            write!(h, "{:?}", self.terrain).expect("hashing cannot fail");
        }
        h.finish()
    }

    /// Hash of everything that has happened in the sim: the state without what it was given
    /// (data files, parameters, plates) and without bookkeeping for the renderer and for
    /// measurements. Golden runs store it: adding a material at the end of the data file does not
    /// change it (cells hold a material's number, so inserting one before others would).
    pub fn result_hash(&self) -> u64 {
        let Sim {
            cell_mm,
            grid,
            bodies,
            debris,
            rng,
            time,
            steps,
            report,
            dt_fine,
            last_dt,
            last_fire,
            debris_acc,
            thermal_acc,
            removed_since_islands,
            steps_since_islands,
            fired,
            post_decision_steps,
            stress_source,
            events,
            spall_this_step,
            shed,
            next_body,
            crew,
            fire,
            fuzes,
            jets,
            loose,
            grains,
            // What it was given (see `state_hash`), and what is derived from that.
            data: _,
            params: _,
            resolution: _,
            seed: _,
            plates: _,
            shapes: _,
            tanks: _,
            tank_shapes: _,
            terrain: _,
            terrain_shapes: _,
            grain_mats: _,
            interiors: _,
            modules: _,
            props: _,
            // Measurements.
            ledger: _,
            cell_updates: _,
            stepped: _,
            diag: _,
            // Scratch space, rebuilt by whoever uses it.
            fresh_holes: _,
            seen: _,
            coef: _,
            unpacked: _,
            contacts: _,
            no_filler: _,
            // Only playback reads it.
            marks: _,
        } = self;
        let mut h = Fnv::default();
        hash_grid(&mut h, grid);
        let mut text = |x: &dyn std::fmt::Debug| write!(h, "{x:?};").expect("hashing cannot fail");
        text(&(cell_mm, time, steps, rng, report));
        text(&(dt_fine, last_dt, last_fire, debris_acc, thermal_acc));
        text(&(removed_since_islands, steps_since_islands, fired));
        text(&(post_decision_steps, stress_source));
        text(&(events, spall_this_step, shed, next_body));
        text(&(bodies, debris));
        let Crew {
            // Comes from the data files.
            def: _,
            cell_mm: _,
            anatomies: _,
            dummies,
            dolls,
            acc,
            pushes,
            unseated,
            pressed,
            // Follows from the rest.
            stances: _,
        } = crew;
        text(&(dummies, dolls, acc, pushes, unseated, pressed));
        if !fuzes.is_none() {
            text(fuzes);
        }
        // (Nor one with no jet in flight.)
        if !jets.is_none() {
            text(jets);
        }
        // (Nor one where no loose filler has been struck.)
        if !loose.is_none() {
            text(loose);
        }
        // (A range where nothing can burn is the same as before there was fire.)
        if !fire.is_none() {
            text(&fire);
        }
        // (Nor one without grains.)
        if !grains.is_none() || self.grains_here() {
            text(&(grains, grid.grains.iter().collect::<Vec<_>>()));
        }
        h.finish()
    }
}

/// Chunk by chunk, so that empty parts of the world cost nothing: a chunk whose cells all have
/// the value that empty air has is left out, and one whose cells are all the same counts as
/// that value.
fn hash_grid(h: &mut Fnv, g: &Grid) {
    let Grid {
        w,
        h: rows,
        cell_mm,
        shift: _,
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
        // Hashed with the sim's grains, where there are any (see `result_hash`).
        grains: _,
        // Counts changes, for whoever wants to know of them (see `state_hash`).
        chunk_version: _,
        // Follows from `mat`.
        count: _,
        // Where to look for loose pieces next (see `state_hash`).
        disturbed: _,
        reshaped: _,
    } = g;
    for n in [*w, *rows, *chunks_w, *chunks_h] {
        h.u64(n as u64);
    }
    h.f32(*cell_mm);
    let zero = [cover, integ, nx, ny, p, disp_x, disp_y, strain, eat, crush];
    // (There is one more face than cells in a row or column.)
    for cy in 0..rows / CHUNK + 1 {
        for cx in 0..w / CHUNK + 1 {
            let at = (cx, cy, cy * g.tiles_w() + cx);
            hash_page(h, at, 0, mat, |v| v as u32);
            hash_page(h, at, 1, owner, |v| v as u32);
            for (n, f) in zero.into_iter().enumerate() {
                hash_page(h, at, 2 + n as u64, f, f32::to_bits);
            }
            hash_page(h, at, 20, temp, f32::to_bits);
            hash_page(h, at, 21, vx, f32::to_bits);
            hash_page(h, at, 22, vy, f32::to_bits);
        }
    }
    for (n, flags) in [chunk_active, chunk_hot].into_iter().enumerate() {
        for c in flags.iter() {
            h.u64(((n as u64) << 32) | c as u64);
        }
    }
}

/// Hash plane number `n` of the chunk `at` (column, row, place in the plane's table).
fn hash_page<T: Value>(
    h: &mut Fnv,
    (cx, cy, tile): (usize, usize, usize),
    n: u64,
    plane: &Plane<T>,
    bits: fn(T) -> u32,
) {
    if plane.is_blank(tile) {
        return;
    }
    let x = plane.page(tile).map(bits);
    // (Whether a page is shared is not state: look.)
    let same = x.iter().all(|v| *v == x[0]);
    if same && x[0] == bits(plane.blank()) {
        return;
    }
    h.u64(((cy as u64) << 40) | ((cx as u64) << 16) | n);
    if same {
        h.u64(x[0] as u64);
    } else {
        h.words(&x);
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
            ScenarioSpec::single_plate(Resolution { cell_mm: 4.0 }, "rha", 60.0, 20.0, "ap", 760.0);
        let (_, sim) = run_with(&GameData::embedded(), &SimParams::default(), &spec);
        let k = sim.grid.solid_cells().find(|&k| sim.grid.mat[k] != 0);
        let k = k.unwrap();
        let h0 = sim.state_hash();
        assert_eq!(h0, sim.clone().state_hash());
        type Edit = fn(&mut Sim, usize);
        let edits: [(&str, Edit); 9] = [
            ("cell owner", |s, k| s.grid.owner[k] += 1),
            ("cell being eaten", |s, k| s.grid.eat[k] += 1e-6),
            ("surface normal", |s, k| s.grid.nx[k] += 1e-6),
            ("chunk flag", |s, _| {
                s.grid.chunk_hot.set(0, !s.grid.chunk_hot.get(0))
            }),
            ("particle mass", |s, _| s.debris[0].mass *= 1.000001),
            ("particle start", |s, _| s.debris[0].ox *= 1.0001),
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
