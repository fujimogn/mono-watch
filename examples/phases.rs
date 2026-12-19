//! Times each phase of one analysis: `cargo run --release --example phases -- <exe> [runs]`.

use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: phases <executable> [runs]");
    let runs: u32 = args.next().map_or(20, |n| n.parse().expect("runs"));
    let mut totals = [Duration::ZERO; 5];
    let mut count = 0;
    for _ in 0..runs {
        let start = Instant::now();
        let data = std::fs::read(&path).expect("read");
        let read = start.elapsed();
        let start = Instant::now();
        let section = mono_watch::text_section(&data).expect("text section");
        let symbols = start.elapsed();
        let start = Instant::now();
        let keys: Vec<String> = section
            .functions
            .iter()
            .map(|f| mono_watch::group_key(&f.name))
            .collect();
        let demangle = start.elapsed();
        let start = Instant::now();
        let analysis = mono_watch::analyze(&data).expect("analyze");
        let whole = start.elapsed();
        let start = Instant::now();
        let record = mono_watch::Record {
            name: "x".into(),
            triple: "t".into(),
            rustc: "r".into(),
            build_conditions: String::new(),
            head: "h".into(),
            analysis,
        };
        let json = serde_json::to_string(&record.to_json()).expect("json");
        let back = mono_watch::Record::from_json(&serde_json::from_str(&json).expect("parse"))
            .expect("record");
        let _ = mono_watch::render(&back, mono_watch::Baseline::NoMergeBase, 20, 5, &[]);
        let record_io = start.elapsed();
        count = keys.len();
        for (total, value) in totals
            .iter_mut()
            .zip([read, symbols, demangle, whole, record_io])
        {
            *total += value;
        }
    }
    let names = [
        "read file",
        "symbols (text_section)",
        "demangle+normalize",
        "analyze (all)",
        "json+render",
    ];
    println!("functions {count}, runs {runs}");
    for (name, total) in names.iter().zip(totals) {
        println!(
            "{name:>22}: {:>9.3} ms",
            total.as_secs_f64() * 1000.0 / f64::from(runs)
        );
    }
}
