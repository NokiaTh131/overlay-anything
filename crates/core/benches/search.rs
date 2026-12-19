//! Criterion benches for search and where_is, plus a p50/p95/max report
//! (N=2000 per query) printed before the criterion runs.
//!
//! Uses the real pack (data/stardew/stardew.pack.sqlite) if present, else a
//! synthetic ~300-entity pack compiled to a temp file.
//!
//!   CARGO_TARGET_DIR=/tmp/target-core cargo bench -p oa-core --bench search

#[path = "../tests/common/mod.rs"]
mod common;

use criterion::Criterion;
use oa_core::{Pack, Season, Weather};
use std::hint::black_box;
use std::time::{Duration, Instant};

const QUERIES: [(&str, &str); 5] = [
    ("exact", "Parsnip"),
    ("prefix", "blue ja"),
    ("full_text", "butterflies"),
    ("typo", "parsnp"),
    ("typo_npc", "abigial"),
];

fn p95_report(pack: &Pack, which: &str) {
    const N: usize = 2000;
    let run = |f: &dyn Fn()| -> (Duration, Duration, Duration) {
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
        (v[N / 2], v[N * 95 / 100], v[N - 1])
    };
    println!("p50/p95/max over {which}, N={N}");
    for (name, q) in QUERIES {
        let (a, b, c) = run(&|| {
            black_box(pack.search(q, 10).unwrap());
        });
        println!("  search/{name:<10} {q:<12} p50 {a:>9.1?}  p95 {b:>9.1?}  max {c:>9.1?}");
    }
    let (a, b, c) = run(&|| {
        black_box(
            pack.where_is("Abigail", Season::Spring, 1, 1100, Weather::Sun)
                .unwrap(),
        );
    });
    println!("  where_is   Abigail      p50 {a:>9.1?}  p95 {b:>9.1?}  max {c:>9.1?}");
}

fn main() {
    let real = common::repo_file("data/stardew/stardew.pack.sqlite");
    let (_tmp, path, which) = if real.exists() {
        (None, real, "real pack")
    } else {
        let t = common::compile_temp(&common::big_doc(300), "bench");
        let p = t.0.clone();
        (Some(t), p, "synthetic 300-entity pack")
    };
    let pack = Pack::open(&path).expect("open pack");
    p95_report(&pack, which);

    let mut c = Criterion::default().configure_from_args();
    {
        let mut g = c.benchmark_group("search");
        for (name, q) in QUERIES {
            g.bench_function(name, |b| b.iter(|| pack.search(black_box(q), 10).unwrap()));
        }
        g.finish();
    }
    c.bench_function("where_is", |b| {
        b.iter(|| {
            pack.where_is(
                black_box("npc:abigail"),
                Season::Spring,
                1,
                black_box(1100),
                Weather::Sun,
            )
            .unwrap()
        })
    });
    c.bench_function("open_pack", |b| {
        b.iter(|| Pack::open(black_box(&path)).unwrap())
    });
    c.final_summary();
}
