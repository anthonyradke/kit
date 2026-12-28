//! Find the peak of the unattenuated EQ on the same 2001-point log grid
//! used by Auto preamp. Only the app's fixed 96 kHz grid is kept between edits.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::{design::SONAR_RATE, Biquad, Curve, Point, MAX_SECTIONS};

const STEPS: usize = 2000;
const COARSE: usize = 100;
const FINE: usize = 20;
const MAX_BLOCKS: usize = STEPS / COARSE;

fn grid(rate: f64) -> Vec<Point> {
    (0..=STEPS)
        .map(|k| 20.0 * 1000f64.powf(k as f64 / STEPS as f64))
        .map(|f| Point::new(2.0 * PI * f / rate))
        .collect()
}

/// Bound each section between two grid points, then multiply those bounds.
/// In x = cos(w), the squared numerator and denominator are quadratics with
/// leading coefficients 4 b0 b2 and 4 a2. In the Bernstein basis over [a,b],
/// a quadratic P has coefficients P(a), (P(a)+P(b)-leading*(b-a)^2)/2, P(b).
/// With positive denominator coefficients the ratio is a weighted average
/// of the three coefficient ratios, so their maximum bounds every point.
fn peak_power(sections: &[Biquad], points: &[Point], mut best: f64) -> Option<f64> {
    // Split 2000 steps into intervals of 100 and then 20. At the leaves,
    // check the remaining points directly. Both endpoints are known.
    if points.len() <= FINE + 1 {
        for p in &points[1..points.len() - 1] {
            let (mut num, mut den) = (1.0, 1.0);
            for q in sections {
                let (n, d) = p.powers(q);
                num *= n;
                den *= d;
            }
            let power = num / den;
            if !num.is_normal() || !den.is_normal() || !power.is_normal() {
                return None;
            }
            best = best.max(power);
        }
        return Some(best);
    }

    let stride = if points.len() == STEPS + 1 { COARSE } else { FINE };
    let count = (points.len() - 1) / stride;
    let mut edges = [1.0; MAX_BLOCKS + 1];
    let mut bounds = [1.0; MAX_BLOCKS];
    for q in sections {
        let (mut n, mut d) = points[0].powers(q);
        let mut left = n / d;
        edges[0] *= left;
        for (i, bound) in bounds[..count].iter_mut().enumerate() {
            let a = &points[i * stride];
            let b = &points[(i + 1) * stride];
            let (nn, dd) = b.powers(q);
            let right = nn / dd;
            edges[i + 1] *= right;
            let delta = 4.0 * (a.c1 - b.c1).powi(2);
            let den = d + dd - q.a2 * delta;
            let middle = if den > (d + dd) * 1e-6 { (n + nn - q.b0 * q.b2 * delta) / den } else { f64::INFINITY };
            *bound *= left.max(right).max(middle);
            (n, d, left) = (nn, dd, right);
        }
    }
    if !edges.iter().all(|x| x.is_normal()) {
        return None;
    }
    best = edges.into_iter().fold(best, f64::max);
    for (i, &bound) in bounds[..count].iter().enumerate() {
        // Leave room for roundoff at low frequencies. If the bound is too
        // close or unbounded, check every interior point on the original grid.
        if !bound.is_normal() || bound * (1.0 + 1e-6) >= best {
            best = peak_power(sections, &points[i * stride..=(i + 1) * stride], best)?;
        }
    }
    Some(best)
}

impl Curve {
    /// The most the filters (without the preamp) lift any frequency from
    /// 20 Hz to 20 kHz, in dB. Zero if they only cut.
    pub fn max_boost_db(&self, rate: f64) -> f64 {
        // cos(w) must be monotone over the sweep. Keep unusual imported
        // curves outside the supported range on the original dB sum.
        let supported = (40000.0..=192000.0).contains(&rate)
            && self.filters.len() <= MAX_SECTIONS
            && self.filters.iter().all(|f| f.valid(rate) && f.freq >= 20.0 && (0.2..=10.0).contains(&f.q));
        let sections: Vec<_> = self.filters.iter().filter(|f| !supported || !f.is_neutral()).map(|f| f.biquad(rate)).collect();
        if sections.is_empty() {
            return 0.0;
        }

        static SONAR_GRID: OnceLock<Vec<Point>> = OnceLock::new();
        let local;
        let points = if rate == SONAR_RATE {
            SONAR_GRID.get_or_init(|| grid(rate))
        } else {
            local = grid(rate);
            &local
        };

        if supported {
            if let Some(best) = peak_power(&sections, points, 1.0) {
                return 10.0 * best.log10();
            }
        }
        points.iter().map(|p| sections.iter().map(|q| p.db(q)).sum::<f64>()).fold(0.0, f64::max)
    }
}
