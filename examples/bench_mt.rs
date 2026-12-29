//! 全コアを同時に使ったときの合計速度(std のみ)。
//! 実行: `cargo run --release --example bench_mt`

use std::sync::Barrier;
use std::time::{Duration, Instant};

const RUN: Duration = Duration::from_secs(2);

/// `threads` 本で `work` を RUN の間まわし、1秒あたりの合計回数を返す。
fn rate<F: Fn() -> Box<dyn FnMut()> + Sync>(threads: usize, setup: F) -> f64 {
    let start = Barrier::new(threads);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut work = setup();
                    start.wait();
                    let t = Instant::now();
                    let mut n = 0u64;
                    while t.elapsed() < RUN {
                        work();
                        n += 1;
                    }
                    n as f64 / t.elapsed().as_secs_f64()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    })
}

fn main() {
    const LEN: usize = 256 * 1024;
    const N: usize = 1 << 15;
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    println!("{}", open_cpu::runtime_summary());
    println!("cores available: {cores}");
    println!("threads |  RAID GF MiB/s  (x) | dot GFLOP/s  (x)");
    let mut base = None;
    let mut counts = vec![1, 2, 4, cores];
    counts.sort_unstable();
    counts.dedup();
    counts.retain(|&c| c <= cores);
    for threads in counts {
        let gf = rate(threads, || {
            let src: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
            let mut dst = vec![0u8; LEN];
            Box::new(move || {
                open_cpu::gf_mul_parity(&mut dst, std::hint::black_box(&src), 0x8d);
                std::hint::black_box(&dst);
            })
        }) * LEN as f64
            / (1024.0 * 1024.0);
        let dot = rate(threads, || {
            let a: Vec<f32> = (0..N).map(|i| (i % 97) as f32 * 0.01).collect();
            let b = a.clone();
            Box::new(move || {
                std::hint::black_box(open_cpu::dot_f32(std::hint::black_box(&a), &b));
            })
        }) * (2 * N) as f64
            / 1e9;
        let (g1, d1) = *base.get_or_insert((gf, dot));
        println!(
            "{threads:>7} | {gf:>14.0} ({:.2}) | {dot:>11.2} ({:.2})",
            gf / g1,
            dot / d1
        );
    }
}
