//! HEAT: the copper jet of a shaped charge. Head-on depth against the published figure, and the
//! trends the plausibility targets ask for: spaced plates degrade it, and it has a best stand-off.

use overmatch_core::range::PlateSpec;
use overmatch_core::scenario::{ScenarioSpec, finish};
use overmatch_core::testing::{cross_check, par_map};
use overmatch_core::{GameData, Resolution, Sim, SimParams, V2};

const SHELL: &str = "heat_105";
/// The thick block the jet digs into, mm.
const BLOCK_MM: f64 = 700.0;
/// Seeds the depths are averaged over: a jet's pieces come out a little off the axis by seeded
/// amounts, so one shot is not the round.
const SEEDS: [u64; 3] = [1, 2, 3];

/// How deep the jet digs into a thick block of RHA, mm, with an optional plate `(material,
/// thickness mm)` set `gap_mm` in front of it (the face of the plate that far from the block's).
fn depth(res: Resolution, front: Option<(&str, f64, f64)>, seed: u64) -> f64 {
    let data = GameData::embedded();
    let v = data.shell(SHELL).expect("heat_105").muzzle_velocity;
    let mut spec = ScenarioSpec::single_plate(res, "rha", BLOCK_MM, 0.0, SHELL, v);
    let gap = front.map_or(0.0, |f| f.2);
    spec.setup.plates[0].center.x = 1300.0 + gap + 0.5 * BLOCK_MM;
    let face = spec.setup.plates[0].center.x - 0.5 * BLOCK_MM;
    if let Some((material, mm, gap)) = front {
        let mut plate: PlateSpec = spec.setup.plates[0].clone();
        plate.material = material.into();
        plate.thickness_mm = mm;
        plate.center = V2::new(face - gap + 0.5 * mm, plate.center.y);
        spec.setup.plates.push(plate);
    }
    spec.aim.x = face - gap - 600.0;
    spec.seed = seed;
    let params = SimParams {
        window_w_mm: (1300.0 + gap + BLOCK_MM + 600.0) as f32,
        ..Default::default()
    };
    let mut sim = Sim::new(&data, params, &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    finish(&mut sim, 1.5e-3);
    sim.jets.deepest.map_or(0.0, |(_, p)| (p.x - face).max(0.0))
}

fn mean_depth(res: Resolution, front: Option<(&'static str, f64, f64)>) -> f64 {
    let all = par_map(SEEDS.to_vec(), |s| depth(res, front, s));
    all.iter().sum::<f64>() / all.len() as f64
}

/// The M456 (105 mm HEAT-T): 400 mm of plate (manufacturer's figure, MSM's M456A2 leaflet, plate
/// per MIL-A-12560). A shaped charge's depth scatters from round to round, so the band is wide;
/// the average over a few seeds must land in it, at each cell size.
#[test]
fn heat_matches_its_published_penetration_head_on() {
    let published = 400.0;
    for res in cross_check() {
        let mm = mean_depth(res, None);
        eprintln!(
            "{} mm cells: heat_105 digs {mm:.0} mm into RHA (published {published})",
            res.cell_mm
        );
        assert!(
            (0.8 * published..=1.2 * published).contains(&mm),
            "{} mm cells: {mm:.0} mm, published {published} mm",
            res.cell_mm
        );
    }
}

/// How deep the jet digs into the block behind `tile_mm` of `material` (or air) lying on it, the
/// charge set off by the same thin sheet in front in every case, so the jet has as far to go.
fn behind_tile(res: Resolution, material: &'static str, tile_mm: f64) -> f64 {
    let sheet = 2.0 * res.cell_mm as f64;
    let all = par_map(SEEDS.to_vec(), |s| {
        let data = GameData::embedded();
        let v = data.shell(SHELL).expect("heat_105").muzzle_velocity;
        let mut spec = ScenarioSpec::single_plate(res, "rha", BLOCK_MM, 0.0, SHELL, v);
        spec.setup.plates[0].center.x = 1600.0 + 0.5 * BLOCK_MM;
        let c = spec.setup.plates[0].center;
        let face = c.x - 0.5 * BLOCK_MM;
        let mut plate = |m: &str, mm: f64, x: f64| {
            let mut p: PlateSpec = spec.setup.plates[0].clone();
            p.material = m.into();
            p.thickness_mm = mm;
            p.center = V2::new(x, c.y);
            spec.setup.plates.push(p);
        };
        plate("mild_steel", sheet, face - tile_mm - 0.5 * sheet);
        if material != "air" {
            plate(material, tile_mm, face - 0.5 * tile_mm);
        }
        spec.aim.x = face - tile_mm - 600.0;
        spec.seed = s;
        let params = SimParams {
            window_w_mm: (1600.0 + BLOCK_MM + 600.0) as f32,
            ..Default::default()
        };
        let mut sim = Sim::new(&data, params, &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        finish(&mut sim, 1.5e-3);
        sim.jets.deepest.map_or(0.0, |(_, p)| (p.x - face).max(0.0))
    });
    all.iter().sum::<f64>() / all.len() as f64
}

/// Ceramic was put into armor to stop jets: a tile of it stops more of a jet than as much RHA does
/// (aimed at about 1.5 times per mm; see the ceramic in materials.ron), so a good deal more per kg.
#[test]
fn ceramic_stops_more_jet_per_mm_than_steel() {
    let tile = 100.0;
    for res in cross_check() {
        let air = behind_tile(res, "air", tile);
        let rha = behind_tile(res, "rha", tile);
        let cer = behind_tile(res, "ceramic", tile);
        let by = (air - cer) / (air - rha).max(1.0);
        eprintln!(
            "{} mm cells: {air:.0} mm into the block behind air, {rha:.0} behind {tile} mm of RHA, {cer:.0} behind ceramic: {by:.2} times RHA per mm",
            res.cell_mm
        );
        assert!(
            by >= 1.2,
            "{} mm cells: {tile} mm of ceramic stops {by:.2} times the jet RHA does",
            res.cell_mm
        );
    }
}

/// A plate far in front of the armor sets the charge off too early: by the time the jet arrives it
/// has broken up and its particles have wandered, so it gets through less steel in all (the plate
/// included) than when it goes off on the armor itself.
#[test]
fn spaced_plates_degrade_heat() {
    for res in cross_check() {
        let plate = 20.0;
        let solid = mean_depth(res, None);
        let spaced = plate + mean_depth(res, Some(("rha", plate, 1500.0)));
        eprintln!(
            "{} mm cells: {solid:.0} mm of steel on its own, {spaced:.0} mm behind a plate 1.5 m out",
            res.cell_mm
        );
        assert!(
            spaced < 0.85 * solid,
            "{} mm cells: {spaced:.0} mm through spaced plates, {solid:.0} mm head-on",
            res.cell_mm
        );
    }
}

/// The charge of the round: how wide it is across, and how far ahead of the mouth of its cone the
/// tip of its nose (where it is set off) lies, mm (from its cells at the finest size).
fn charge_of(data: &GameData) -> (f64, f64) {
    let def = data.shell(SHELL).expect("heat_105");
    let cell = Resolution::PRESETS
        .iter()
        .map(|p| p.1)
        .fold(f32::MAX, f32::min) as f64;
    let cells = overmatch_core::shell::build_cells(def, data, cell);
    let filler = |m| data.mat(m).detonates.is_some();
    let charge = cells.iter().filter(|c| filler(c.mat));
    let (lo, hi) = charge.fold((f64::MAX, f64::MIN), |(l, h), c| (l.min(c.b), h.max(c.b)));
    // The mouth of the cone: the front of the liner, the metal that flows into a jet against the
    // charge.
    let touches = |c: &overmatch_core::shell::ShellCell| {
        cells
            .iter()
            .any(|f| filler(f.mat) && (f.ka - c.ka).abs() <= 1 && (f.kb - c.kb).abs() <= 1)
    };
    let mouth = cells
        .iter()
        .filter(|c| data.mat(c.mat).jet.is_some() && touches(c))
        .map(|c| c.a)
        .fold(f64::MIN, f64::max);
    let tip = cells.iter().map(|c| c.a).fold(f64::MIN, f64::max);
    (hi - lo + cell, tip - mouth)
}

/// How deep the jet digs into the block when the charge goes off `cds` charge diameters from it
/// (set off by a thin sheet that far, less the nose ahead of the cone, in front of the block).
fn at_standoff(res: Resolution, cds: f64, seed: u64) -> f64 {
    let data = GameData::embedded();
    let (cd, nose) = charge_of(&data);
    let sheet = 2.0 * res.cell_mm as f64;
    let gap = cds * cd - nose;
    let v = data.shell(SHELL).expect("heat_105").muzzle_velocity;
    let mut spec = ScenarioSpec::single_plate(res, "rha", BLOCK_MM, 0.0, SHELL, v);
    spec.setup.plates[0].center.x = 1300.0 + gap + 0.5 * BLOCK_MM;
    let c = spec.setup.plates[0].center;
    let face = c.x - 0.5 * BLOCK_MM;
    let mut plate: PlateSpec = spec.setup.plates[0].clone();
    plate.material = "mild_steel".into();
    plate.thickness_mm = sheet;
    plate.center = V2::new(face - gap - 0.5 * sheet, c.y);
    spec.setup.plates.push(plate);
    spec.aim.x = face - gap - 600.0;
    spec.seed = seed;
    let params = SimParams {
        window_w_mm: (1300.0 + gap + BLOCK_MM + 600.0) as f32,
        ..Default::default()
    };
    let mut sim = Sim::new(&data, params, &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    finish(&mut sim, 1.5e-3);
    sim.jets.deepest.map_or(0.0, |(_, p)| (p.x - face).max(0.0))
}

/// A jet goes deeper the longer it has stretched before it reaches the plate, until it has broken
/// up and its particles wander off the line: the deepest hole comes at a stand-off of a few charge
/// diameters (about 4 to 6 for a copper cone), well past both a charge set off close to the plate
/// and one far from it. Nothing here is set for it: it comes from the jet's stretch and breakup.
#[test]
fn heat_digs_deepest_at_a_few_charge_diameters() {
    let standoffs = [1.5, 2.5, 3.5, 4.5, 5.5, 7.0, 9.0, 12.0];
    let mut curves = Vec::new();
    for res in cross_check() {
        let runs: Vec<(f64, u64)> = standoffs
            .iter()
            .flat_map(|&s| SEEDS.iter().map(move |&seed| (s, seed)))
            .collect();
        let depths = par_map(runs, |(s, seed)| at_standoff(res, s, seed));
        let mean: Vec<f64> = depths
            .chunks(SEEDS.len())
            .map(|d| d.iter().sum::<f64>() / d.len() as f64)
            .collect();
        for (s, d) in standoffs.iter().zip(&mean) {
            eprintln!("{} mm cells: {s} charge diameters, {d:.0} mm", res.cell_mm);
        }
        curves.push((res, mean));
    }
    for (res, mean) in curves {
        let best = (0..mean.len())
            .max_by(|&a, &b| mean[a].total_cmp(&mean[b]))
            .unwrap();
        let (near, far, top) = (mean[0], mean[mean.len() - 1], mean[best]);
        assert!(
            (4.0..=6.0).contains(&standoffs[best]),
            "{} mm cells: deepest at {} charge diameters",
            res.cell_mm,
            standoffs[best]
        );
        // (Clearly deeper than both ends: not a flat curve.)
        assert!(
            top > 1.08 * near && top > 1.15 * far,
            "{} mm cells: {top:.0} mm at best, {near:.0} close in, {far:.0} far out",
            res.cell_mm
        );
    }
}
