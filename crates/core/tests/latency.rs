//! p50/p95/max latency per query kind, N=2000 runs each, on the real pack if
//! present, else a synthetic ~300-entity pack. Asserts p95 < 5 ms only in
//! optimised builds (`cargo test --release -p oa-core --test latency -- --nocapture`).
mod common;

use oa_core::{Pack, Season, Weather};
use std::time::{Duration, Instant};

const N: usize = 2000;

fn pct(sorted: &[Duration], p: f64) -> Duration {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

/// Runs `f` N times; returns (p50, p95, max).
pub fn measure(mut f: impl FnMut()) -> (Duration, Duration, Duration) {
    for _ in 0..50 {
        f();
    }
    let mut v: Vec<Duration> = (0..N)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .collect();
    v.sort();
    (pct(&v, 0.5), pct(&v, 0.95), *v.last().unwrap())
}

#[test]
fn p95_latency() {
    let real = common::repo_file("data/stardew/stardew.pack.sqlite");
    let (_tmp, path, which) = if real.exists() {
        (None, real, "real pack")
    } else {
        let t = common::compile_temp(&common::big_doc(300), "latency");
        let p = t.0.clone();
        (Some(t), p, "synthetic 300-entity pack")
    };
    let pack = Pack::open(&path).unwrap();
    println!(
        "latency over {which}, N={N} ({})",
        if cfg!(debug_assertions) {
            "debug build: numbers are pessimistic"
        } else {
            "release"
        }
    );
    let mut worst = Duration::ZERO;
    for (name, q) in [
        ("exact", "Parsnip"),
        ("prefix", "blue ja"),
        ("full-text", "butterflies"),
        ("typo", "parsnp"),
        ("typo2", "abigial"),
        ("miss", "zzzzzzzzz"),
    ] {
        let (p50, p95, max) = measure(|| {
            std::hint::black_box(pack.search(q, 10).unwrap());
        });
        println!("  search {name:<10} {q:<12} p50 {p50:>9.1?}  p95 {p95:>9.1?}  max {max:>9.1?}");
        worst = worst.max(p95);
    }
    let (p50, p95, max) = measure(|| {
        std::hint::black_box(
            pack.where_is("Abigail", Season::Spring, 1, 1100, Weather::Sun)
                .unwrap(),
        );
    });
    println!("  where_is   Abigail      p50 {p50:>9.1?}  p95 {p95:>9.1?}  max {max:>9.1?}");
    worst = worst.max(p95);
    if !cfg!(debug_assertions) {
        assert!(worst < Duration::from_millis(5), "p95 {worst:?} >= 5ms");
    }
}
