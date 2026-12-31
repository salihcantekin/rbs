//! Throwaway measurement, not for main: NDI picture written through the helper's own
//! buffer (today) against converted straight into the ring slot.
#![allow(missing_docs, dead_code, clippy::print_stdout, unreachable_pub)]

use std::hint::black_box;
use std::time::{Duration, Instant};

#[path = "../src/convert.rs"]
mod convert;

fn median(mut f: impl FnMut(usize)) -> f64 {
    let start = Instant::now();
    let mut v = Vec::new();
    for i in 0..210usize {
        let due = start + Duration::from_micros(16_667 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let t = Instant::now();
        f(i);
        if i >= 30 {
            v.push(t.elapsed());
        }
    }
    v.sort_unstable();
    v[v.len() / 2].as_secs_f64() * 1e3
}

fn main() {
    println!("ms per picture, median of 180 at 60 Hz");
    for (name, w, h) in [("1080p", 1920usize, 1080usize), ("2160p", 3840, 2160)] {
        let srcs: Vec<_> = (0..4u8).map(|s| vec![s * 50 + 20; w * h * 2]).collect();
        let n = w * h * 3 / 2;
        let mut slots: Vec<_> = (0..4).map(|_| vec![1u8; n]).collect();
        let mut conv = vec![1u8; n];
        let today = median(|i| {
            convert::uyvy_to_nv12(&srcs[i % 4], w * 2, w, h, &mut conv);
            slots[i % 4].copy_from_slice(&conv);
            black_box(&slots);
        });
        let direct = median(|i| {
            convert::uyvy_to_nv12(&srcs[i % 4], w * 2, w, h, &mut slots[i % 4]);
            black_box(&slots);
        });
        println!("ndi uyvy {name}: today {today:.3}  direct {direct:.3}");
    }
}
