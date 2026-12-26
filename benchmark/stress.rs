// Keeps every core busy at normal priority. Usage: stress [seconds], default 60. Always stops by itself.
use std::time::{Duration, Instant};
fn main() {
    let secs = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let end = Instant::now() + Duration::from_secs(secs);
    let n = std::thread::available_parallelism().map_or(8, |n| n.get());
    println!("busy for {secs} s");
    let t: Vec<_> = (0..n)
        .map(|_| {
            std::thread::spawn(move || {
                let mut x = 1u64;
                while Instant::now() < end {
                    for _ in 0..100_000 {
                        x = std::hint::black_box(
                            x.wrapping_mul(6364136223846793005).wrapping_add(1),
                        );
                    }
                }
            })
        })
        .collect();
    for h in t {
        let _ = h.join();
    }
}
