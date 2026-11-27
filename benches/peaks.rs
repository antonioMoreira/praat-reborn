use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use praat_reborn::peaks::{Column, Peaks};

/// Deterministic pseudo-speech: noise bursts with a slow envelope.
fn signal(n: usize) -> Vec<f32> {
    let mut x = 0x2545F491u32;
    (0..n)
        .map(|i| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let env = ((i as f32 / 4000.0).sin() * 0.5 + 0.5).powi(3);
            noise * env * 0.8
        })
        .collect()
}

fn bench(c: &mut Criterion) {
    // 10 minutes at 48 kHz (28.8 M samples).
    let samples = signal(48_000 * 600);
    let mut g = c.benchmark_group("peaks");
    g.sample_size(10);
    g.bench_function("build 10 min @ 48 kHz", |b| b.iter(|| Peaks::build(black_box(&samples))));

    let peaks = Peaks::build(&samples);
    let mut cols = vec![Column::default(); 1920];
    let n = samples.len() as f64;
    g.sample_size(100);
    g.bench_function("frame 1920 px, whole file", |b| {
        b.iter(|| peaks.columns(&samples, 0.0, n / 1920.0, black_box(&mut cols)))
    });
    g.bench_function("frame 1920 px, 4 s window", |b| {
        b.iter(|| peaks.columns(&samples, 1.0e6, 48_000.0 * 4.0 / 1920.0, black_box(&mut cols)))
    });
    g.bench_function("frame 1920 px, 20 ms window (raw samples)", |b| {
        b.iter(|| peaks.columns(&samples, 1.0e6, 960.0 / 1920.0, black_box(&mut cols)))
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
