//! External ballistics from the muzzle to the target window (coarse fixed timestep).

use crate::geom::V2;

pub const AIR_DENSITY: f64 = 1.225;
pub const G: f64 = 9.81;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightResult {
    /// Velocity when reaching the target window, m/s.
    pub velocity: V2,
    /// Height above ground on arrival, m.
    pub height_m: f64,
    pub time_s: f64,
    /// Hit the ground before reaching the target.
    pub grounded: bool,
}

/// Fly a shell from (0, gun_height) at `elevation_deg` until x = range_m.
pub fn fly(
    range_m: f64,
    gun_height_m: f64,
    elevation_deg: f64,
    muzzle_v: f64,
    mass_kg: f64,
    caliber_mm: f64,
    cd: f64,
) -> FlightResult {
    let shot = (range_m, gun_height_m, elevation_deg);
    flown(shot, (muzzle_v, mass_kg, caliber_mm, cd), |_| {})
}

/// The same flight, every point it passes (m, from the gun's foot; the first is the muzzle, the
/// last where it reaches x = range_m or the ground), about one each millisecond. For drawing the
/// shot (the cinematic shot's bullet cam): never used by the sim, and `fly` is the same steps.
pub fn fly_path(
    range_m: f64,
    gun_height_m: f64,
    elevation_deg: f64,
    muzzle_v: f64,
    mass_kg: f64,
    caliber_mm: f64,
    cd: f64,
) -> Vec<V2> {
    let mut out = vec![V2::new(0.0, gun_height_m)];
    let shot = (range_m, gun_height_m, elevation_deg);
    flown(shot, (muzzle_v, mass_kg, caliber_mm, cd), |p| out.push(p));
    out
}

/// `fly`'s steps, with each point passed to `each`.
fn flown(
    (range_m, gun_height_m, elevation_deg): (f64, f64, f64),
    (muzzle_v, mass_kg, caliber_mm, cd): (f64, f64, f64, f64),
    mut each: impl FnMut(V2),
) -> FlightResult {
    let area = std::f64::consts::PI * (caliber_mm * 0.5e-3).powi(2);
    let k = 0.5 * AIR_DENSITY * cd * area / mass_kg;
    let mut p = V2::new(0.0, gun_height_m);
    let mut v = V2::from_angle(elevation_deg.to_radians()) * muzzle_v;
    let dt = 1e-3;
    let mut t = 0.0;
    let accel = |v: V2| -> V2 { v * (-k * v.len()) + V2::new(0.0, -G) };
    while p.x < range_m {
        // Midpoint (RK2).
        let a1 = accel(v);
        let vm = v + a1 * (dt * 0.5);
        let pm_v = vm;
        let a2 = accel(vm);
        let np = p + pm_v * dt;
        let nv = v + a2 * dt;
        if np.x >= range_m {
            let f = (range_m - p.x) / (np.x - p.x);
            p = p + (np - p) * f;
            v = v + (nv - v) * f;
            t += dt * f;
            each(p);
            break;
        }
        p = np;
        v = nv;
        t += dt;
        each(p);
        if p.y < 0.0 {
            return FlightResult {
                velocity: v,
                height_m: p.y,
                time_s: t,
                grounded: true,
            };
        }
        if t > 30.0 {
            break;
        }
    }
    FlightResult {
        velocity: v,
        height_m: p.y,
        time_s: t,
        grounded: false,
    }
}

/// Elevation (degrees) that puts the shell at `target_height_m` at `range_m` (bisection).
pub fn solve_elevation(
    range_m: f64,
    gun_height_m: f64,
    target_height_m: f64,
    muzzle_v: f64,
    mass_kg: f64,
    caliber_mm: f64,
    cd: f64,
) -> f64 {
    let (mut lo, mut hi) = (-10.0f64, 20.0f64);
    for _ in 0..50 {
        let mid = 0.5 * (lo + hi);
        let r = fly(
            range_m,
            gun_height_m,
            mid,
            muzzle_v,
            mass_kg,
            caliber_mm,
            cd,
        );
        let h = if r.grounded { -1e9 } else { r.height_m };
        if h < target_height_m {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_slows_and_light_shells_slow_faster() {
        let ap = fly(1000.0, 2.0, 0.3, 760.0, 6.5, 76.2, 0.32);
        let apcr = fly(1000.0, 2.0, 0.3, 960.0, 3.0, 76.2, 0.36);
        assert!(ap.velocity.len() < 760.0);
        let ap_loss = 1.0 - ap.velocity.len() / 760.0;
        let apcr_loss = 1.0 - apcr.velocity.len() / 960.0;
        assert!(apcr_loss > ap_loss);
        let e = solve_elevation(1000.0, 2.0, 0.5, 760.0, 6.5, 76.2, 0.32);
        let r = fly(1000.0, 2.0, e, 760.0, 6.5, 76.2, 0.32);
        assert!((r.height_m - 0.5).abs() < 1e-3);
        // The path drawn is the same flight, from the muzzle to the end.
        let path = fly_path(1000.0, 2.0, e, 760.0, 6.5, 76.2, 0.32);
        assert_eq!(path[0], V2::new(0.0, 2.0));
        let end = path.last().unwrap();
        assert_eq!((end.x, end.y), (1000.0, r.height_m));
        assert!(path.windows(2).all(|w| w[1].x > w[0].x));
    }
}
