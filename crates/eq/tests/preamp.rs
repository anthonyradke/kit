use std::hint::black_box;
use std::time::{Duration, Instant};

use kit_eq::{Curve, Filter, Kind, Processor};

// The original sweep. Keep the grid and the dB sum independent of the fast path.
fn reference(curve: &Curve, rate: f64) -> f64 {
    let filters = Curve { preamp_db: 0.0, filters: curve.filters.clone() };
    (0..=2000)
        .map(|k| 20.0 * 1000f64.powf(k as f64 / 2000.0))
        .map(|freq| filters.response_db(freq, rate))
        .fold(0.0, f64::max)
}

// Include the enabled 0 dB bands and the sliders, as in the app.
fn presets() -> [(&'static str, Curve); 4] {
    let pk = |freq, gain: f32, q: f32| Filter::new(Kind::Peaking, freq, gain as f64, q as f64);
    let flat = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000].map(|f| pk(f as f64, 0.0, 1.414));
    let tony = [
        pk(55.0, 4.0, 0.707),
        pk(100.0, 3.0, 0.707),
        pk(600.0, 4.0, 4.0),
        pk(5000.0, 2.0, 0.707),
        pk(8000.0, 3.0, 0.707),
        pk(12000.0, 3.0, 0.707),
        pk(80.0, 3.3, 0.707),
        pk(2000.0, 1.8, 0.5),
        pk(8000.0, 2.3, 0.707),
    ];
    let deep = [
        pk(31.0, 0.0, 0.707),
        pk(60.0, 6.0, 0.707),
        pk(150.0, 3.0, 0.707),
        pk(350.0, -2.5, 0.707),
        pk(500.0, 0.0, 0.707),
        pk(1000.0, 0.0, 0.707),
        pk(2000.0, 0.0, 0.707),
        pk(4000.0, 0.0, 0.707),
        pk(11000.0, 3.0, 0.707),
        pk(16000.0, 0.0, 0.707),
        pk(80.0, 2.0, 0.707),
        pk(2000.0, 1.5, 0.5),
        pk(8000.0, 2.5, 0.707),
    ];
    let mixed = [
        Filter::new(Kind::HighPass, 20.0, 0.0, 10.0),
        Filter::new(Kind::LowShelf, 30.0, 10.0, 0.2),
        pk(80.0, -10.0, 10.0),
        pk(150.0, 4.5, 0.2),
        pk(300.0, -6.5, 1.0),
        pk(600.0, 1.5, 4.0),
        pk(1000.0, 3.5, 2.0),
        pk(5000.0, -3.0, 0.707),
        Filter::new(Kind::HighShelf, 16000.0, -10.0, 10.0),
        Filter::new(Kind::LowPass, 20000.0, 0.0, 0.2),
        pk(80.0, 12.0, 0.707),
        pk(2000.0, -12.0, 0.5),
        pk(8000.0, 12.0, 0.707),
    ];
    [
        ("Flat", Curve { preamp_db: 0.0, filters: flat.into() }),
        ("Tony", Curve { preamp_db: 0.0, filters: tony.into() }),
        ("Deep Bass", Curve { preamp_db: 0.0, filters: deep.into() }),
        ("Mixed", Curve { preamp_db: 0.0, filters: mixed.into() }),
    ]
}

#[test]
fn auto_preamp_matches_the_original_sweep() {
    for (name, mut curve) in presets() {
        curve.preamp_db = -17.0;
        for rate in [44100.0, 48000.0, 88200.0, 96000.0, 192000.0] {
            let expected = reference(&curve, rate);
            let actual = curve.max_boost_db(rate);
            assert!((expected - actual).abs() < 1e-9, "{name} at {rate}: expected {expected}, got {actual}");
        }
    }
}

#[test]
fn auto_preamp_covers_the_full_band_range() {
    let mut curve = Curve::default();
    assert_eq!(curve.max_boost_db(96000.0), 0.0);
    for kind in [Kind::Peaking, Kind::LowShelf, Kind::HighShelf, Kind::LowPass, Kind::HighPass] {
        for freq in [20.0, 21.0, 103.0, 1200.0, 11347.0, 20000.0] {
            for (gain, q) in [(-10.0, 0.2), (10.0, 10.0), (-10.0, 10.0), (0.0, 1.0)] {
                curve.filters = vec![Filter::new(kind, freq, gain, q); 10];
                let expected = reference(&curve, 96000.0);
                let actual = curve.max_boost_db(96000.0);
                assert!((expected - actual).abs() < 1e-9, "{kind:?} {freq} Hz {gain} dB Q {q}: {expected} vs {actual}");
            }
        }
    }
}

#[test]
fn narrow_overlapping_bands_can_peak_either_side_of_a_grid_boundary() {
    for k in [1, 19, 20, 21, 99, 100, 101, 499, 500, 501, 999, 1000, 1001, 1771, 1999] {
        let center = 20.0 * 1000f64.powf(k as f64 / 2000.0);
        let curve = Curve {
            preamp_db: -2.0,
            filters: vec![
                Filter::new(Kind::Peaking, center, 10.0, 10.0),
                Filter::new(Kind::Peaking, (center * 1.02).min(20000.0), -9.5, 10.0),
                Filter::new(Kind::HighShelf, center, 5.0, 10.0),
                Filter::new(Kind::LowShelf, center, 5.0, 10.0),
            ],
        };
        for rate in [44100.0, 96000.0, 192000.0] {
            let expected = reference(&curve, rate);
            let actual = curve.max_boost_db(rate);
            assert!((expected - actual).abs() < 1e-9, "point {k} at {rate}: {expected} vs {actual}");
        }
    }
}

#[test]
fn auto_preamp_preserves_the_db_sum_for_extreme_inputs() {
    let boost = Filter::new(Kind::Peaking, 1000.0, 40.0, 1.0);
    let mut cancel = vec![Filter { gain_db: -40.0, ..boost }; 100];
    cancel.extend([boost; 101]);
    for filters in [
        vec![boost; 100], // power product overflows
        cancel,           // underflows before the boosts
        vec![boost, Filter { gain_db: 0.0, q: 0.0, ..boost }],
        vec![boost, Filter { freq: f64::NAN, ..boost }],
    ] {
        let curve = Curve { preamp_db: 7.0, filters };
        assert!((reference(&curve, 96000.0) - curve.max_boost_db(96000.0)).abs() < 1e-9);
    }
    // A low pass has zero power exactly at Nyquist. The resonance at a
    // lower frequency must still count when a product cannot be used.
    let curve = Curve { preamp_db: 0.0, filters: vec![Filter::new(Kind::LowPass, 1000.0, 0.0, 10.0)] };
    for rate in [0.0, 32000.0, 40000.0, f64::NAN] {
        assert!((reference(&curve, rate) - curve.max_boost_db(rate)).abs() < 1e-9);
    }
}

#[test]
fn compare_varied_curves() {
    let mut seed = 328155u32;
    let mut rand = |max: u32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed as u64 * max as u64) >> 32) as u32
    };
    let mut error = 0.0f64;
    for i in 0..2000 {
        let rate = [44100.0, 48000.0, 88200.0, 96000.0, 192000.0][i % 5];
        let mut curve = Curve::default();
        for _ in 0..10 {
            let kind = match rand(16) {
                1 => Kind::LowPass,
                3 => Kind::HighPass,
                4..=6 => Kind::LowShelf,
                7..=9 => Kind::HighShelf,
                _ => Kind::Peaking,
            };
            let freq = (20.0 * 1000f64.powf(rand(2001) as f64 / 2000.0)).round();
            let gain = (rand(41) as f64 - 20.0) * 0.5;
            let q = (rand(9801) as f64 + 200.0) / 1000.0;
            curve.filters.push(Filter::new(kind, freq, gain, q));
        }
        for (f, q) in [(80.0, 0.707), (2000.0, 0.5), (8000.0, 0.707)] {
            curve.filters.push(Filter::new(Kind::Peaking, f, (rand(241) as f64 - 120.0) * 0.1, q));
        }
        let expected = reference(&curve, rate);
        let actual = curve.max_boost_db(rate);
        assert!((expected - actual).abs() < 1e-9, "case {i}: {expected} vs {actual}");
        error = error.max((expected - actual).abs());
    }
    println!("worst absolute difference: {error} dB");
}

// Median of warmed batches. Return microseconds per call, with no timing assertions.
fn measure<T>(mut f: impl FnMut() -> T) -> f64 {
    let mut batch = |n| {
        let start = Instant::now();
        for _ in 0..n {
            black_box(f());
        }
        start.elapsed()
    };
    let mut n = 1;
    while batch(n) < Duration::from_millis(12) {
        n *= 2;
    }
    let mut times = [Duration::ZERO; 9];
    for t in &mut times {
        *t = batch(n);
    }
    times.sort_unstable();
    times[4].as_secs_f64() * 1e6 / n as f64
}

// cargo test -p kit-eq --locked -j 2 --release --test preamp -- --ignored --nocapture
#[test]
#[ignore = "release microbenchmark"]
fn eq_timings() {
    for (name, curve) in presets() {
        let old = measure(|| reference(black_box(&curve), black_box(96000.0)));
        let auto = measure(|| black_box(&curve).max_boost_db(black_box(96000.0)));
        let design = measure(|| black_box(&curve).design(black_box(48000.0)));
        let mut processor = Processor::new(&curve.design(48000.0), 48000, 2, true);
        let input: [f32; 960] = std::array::from_fn(|i| (i as f32 * 0.13).sin() * 1.2);
        let process = measure(|| {
            let mut buf = *black_box(&input);
            processor.process(&mut buf);
            black_box(&buf);
        });
        println!("{name}: Auto {old:.3} -> {auto:.3} us ({:.1}x), design {design:.3} us, 480 stereo frames {process:.3} us", old / auto);
    }
}
