//! Fitting a biquad curve to a measured response (Nelder-Mead on the dB
//! error over the log grid, 20 Hz to 20 kHz).

use kit_eq::{Curve, ResponseGrid};

use crate::model::RATE;

pub struct Fit {
    pub curve: Curve,
    pub rms_db: f64,
    pub max_db: f64,
}

/// Error of `curve` run at `rate` against `target` (dB on `grid`): (rms, max abs).
pub fn error(curve: &Curve, rate: f64, grid: &[f64], target: &[f64]) -> (f64, f64) {
    ResponseGrid::new(rate, grid).error_db(curve, target)
}

// A reflection, expansion or contraction replaces only the worst point.
// Insert it after ties to preserve the ordering of a stable sort.
fn insert_last(pts: &mut [(Vec<f64>, f64)]) {
    let (last, rest) = pts.split_last().unwrap();
    let index = rest.partition_point(|p| !p.1.total_cmp(&last.1).is_gt());
    pts[index..].rotate_right(1);
}

fn nelder_mead(cost: &dyn Fn(&[f64]) -> f64, x0: &[f64], step: &[f64], iters: usize) -> Vec<f64> {
    let n = x0.len();
    let mut pts = vec![(x0.to_vec(), cost(x0))];
    for i in 0..n {
        let mut p = x0.to_vec();
        p[i] += step[i];
        let value = cost(&p);
        pts.push((p, value));
    }
    pts.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut centroid = vec![0.0; n];
    for _ in 0..iters {
        if (pts[n].1 - pts[0].1).abs() < 1e-12 {
            break;
        }
        centroid.fill(0.0);
        for (point, _) in &pts[..n] {
            for (sum, x) in centroid.iter_mut().zip(point) {
                *sum += x;
            }
        }
        for sum in &mut centroid {
            *sum /= n as f64;
        }
        let along = |t: f64| -> Vec<f64> { (0..n).map(|j| centroid[j] + t * (pts[n].0[j] - centroid[j])).collect() };
        let r = along(-1.0);
        let fr = cost(&r);
        if fr < pts[0].1 {
            let e = along(-2.0);
            let fe = cost(&e);
            pts[n] = if fe < fr { (e, fe) } else { (r, fr) };
        } else if fr < pts[n - 1].1 {
            pts[n] = (r, fr);
        } else {
            let c = if fr < pts[n].1 { along(-0.5) } else { along(0.5) };
            let fc = cost(&c);
            if fc < pts[n].1.min(fr) {
                pts[n] = (c, fc);
            } else {
                let (best, rest) = pts.split_first_mut().unwrap();
                for (point, value) in rest {
                    for (x, &origin) in point.iter_mut().zip(&best.0) {
                        *x = origin + 0.5 * (*x - origin);
                    }
                    *value = cost(point);
                }
                pts.sort_by(|a, b| a.1.total_cmp(&b.1));
                continue;
            }
        }
        insert_last(&mut pts);
    }
    pts.swap_remove(0).0
}

/// Fit every parameter of `start`, run at 48 kHz, to `target`.
/// Frequencies and Qs move on a log scale.
pub fn fit(start: &Curve, grid: &[f64], target: &[f64]) -> Fit {
    let encode = |c: &Curve| -> Vec<f64> {
        let mut p = vec![c.preamp_db];
        for f in &c.filters {
            p.extend([f.freq.ln(), f.gain_db, f.q.ln()]);
        }
        p
    };
    let decode = |p: &[f64]| -> Curve {
        let mut c = start.clone();
        c.preamp_db = p[0];
        for (k, f) in c.filters.iter_mut().enumerate() {
            let q = &p[1 + 3 * k..4 + 3 * k];
            f.freq = q[0].exp().clamp(10.0, 23000.0);
            f.gain_db = q[1];
            f.q = q[2].exp().clamp(0.1, 20.0);
        }
        c
    };
    let response = ResponseGrid::new(RATE, grid);
    let cost = |p: &[f64]| response.error_db(&decode(p), target).0;
    let mut p = encode(start);
    // Half a dB for the preamp and each gain, a tenth (in log units) for frequencies and Qs.
    let step: Vec<f64> = (0..p.len()).map(|i| if i == 0 || (i - 1) % 3 == 1 { 0.5 } else { 0.1 }).collect();
    // Restarts get Nelder-Mead out of the corners it collapses into.
    for _ in 0..12 {
        p = nelder_mead(&cost, &p, &step, 4000 * p.len());
    }
    let curve = decode(&p);
    let (rms_db, max_db) = response.error_db(&curve, target);
    Fit { curve, rms_db, max_db }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_the_worst_point_preserves_stable_order() {
        for cost in [-1.0, 0.0, 0.5, 1.0, 3.0, 4.0] {
            let mut points: Vec<_> = [0.0_f64, 1.0, 1.0, 3.0, cost].into_iter().enumerate().map(|(i, e)| (vec![i as f64], e)).collect();
            let mut expected = points.clone();
            expected.sort_by(|a, b| a.1.total_cmp(&b.1));
            insert_last(&mut points);
            assert_eq!(points, expected);
        }
    }

    #[test]
    fn cached_responses_are_identical_at_every_measured_frequency() {
        let grid = crate::analyze::grid();
        for rate in [44100.0, RATE, 96000.0] {
            let cache = ResponseGrid::new(rate, &grid);
            let mut curve = crate::model::sonar_main();
            for i in 0..curve.filters.len() {
                curve.preamp_db = -2.0;
                curve.filters[i].gain_db -= 3.0;
                let actual: Vec<_> = cache.response_db(&curve).collect();
                let expected: Vec<_> = grid.iter().map(|&f| curve.response_db(f, rate)).collect();
                assert_eq!(actual, expected);
                assert_eq!(cache.error_db(&curve, &expected), (0.0, 0.0));
            }
        }
    }
}
