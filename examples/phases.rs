//! Times each phase of one run: `cargo run --release --example phases -- <exe> [runs]`.

use std::time::{Duration, Instant};

use mono_watch::{Base, Conditions, ReadOptions, Record, RenderOptions};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: phases <executable> [runs]");
    let runs: u32 = args.next().map_or(20, |n| n.parse().expect("runs"));
    let mut totals = [Duration::ZERO; 4];
    let mut count = 0;
    for _ in 0..runs {
        let start = Instant::now();
        let analysis =
            mono_watch::analyze_file(path.as_ref(), &ReadOptions::default()).expect("analyze");
        let analyze = start.elapsed();
        count = analysis.groups.len();
        let start = Instant::now();
        let record = Record::new(Conditions::new("x", "t", "r", ""), "h", analysis);
        let json = record.to_json_string();
        let write = start.elapsed();
        let start = Instant::now();
        let back = Record::from_json_str(&json).expect("record");
        let read = start.elapsed();
        let start = Instant::now();
        let _ = mono_watch::render_text(&back, Base::NotGiven, &RenderOptions::default());
        let render = start.elapsed();
        for (total, value) in totals.iter_mut().zip([analyze, write, read, render]) {
            *total += value;
        }
    }
    let names = [
        "analyze_file",
        "record to JSON",
        "record from JSON",
        "render_text",
    ];
    println!("groups {count}, runs {runs}");
    for (name, total) in names.iter().zip(totals) {
        println!(
            "{name:>18}: {:>9.3} ms",
            total.as_secs_f64() * 1000.0 / f64::from(runs)
        );
    }
}
