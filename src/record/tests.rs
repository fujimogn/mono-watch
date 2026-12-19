use std::path::Path;

use super::{Record, build_key, cache_path};
use crate::read::{Analysis, Group};

fn record(conditions: &str, text: u64, groups: &[(&str, u64, u64)]) -> Record {
    let groups: Vec<Group> = groups
        .iter()
        .map(|&(key, copies, bytes)| Group {
            key: key.to_owned(),
            krate: "a".to_owned(),
            copies,
            bytes,
        })
        .collect();
    Record {
        name: "app".to_owned(),
        triple: "aarch64-apple-darwin".to_owned(),
        rustc: "1.100.1".to_owned(),
        build_conditions: conditions.to_owned(),
        head: "0123456789abcdef".to_owned(),
        analysis: Analysis {
            section: "__text".to_owned(),
            text_bytes: text,
            file_bytes: text * 2,
            counted_bytes: groups.iter().map(|g| g.bytes).sum(),
            groups,
        },
    }
}

#[test]
fn json_round_trips() {
    let original = record(
        "profile=release",
        1_000,
        &[("a::f", 2, 600), ("a::g", 1, 100)],
    );
    let back = Record::from_json(&original.to_json()).expect("parse");
    assert_eq!(back, original);
    let mut wrong = original.to_json();
    wrong["schema"] = 2.into();
    assert!(Record::from_json(&wrong).is_err());
    let mut broken = original.to_json();
    broken["counted_bytes"] = 1_001.into();
    assert!(
        Record::from_json(&broken)
            .expect_err("counted above text")
            .contains("1001 bytes")
    );
}

#[test]
fn build_conditions_separate_the_cache() {
    let dir = Path::new("/cache");
    let default = cache_path(
        dir,
        "app",
        "x86_64-unknown-linux-gnu",
        "1.100.1",
        "rustflags=",
        "abc",
    );
    let native = cache_path(
        dir,
        "app",
        "x86_64-unknown-linux-gnu",
        "1.100.1",
        "rustflags=-Ctarget-cpu=native",
        "abc",
    );
    assert_ne!(default, native);
    assert_eq!(build_key("rustflags="), build_key("rustflags="));
    assert_eq!(build_key(""), "cbf29ce484222325");
    assert!(default.ends_with("app/abc.json"), "{}", default.display());
}

#[test]
fn a_record_whose_groups_disagree_with_its_total_is_rejected() {
    let original = record("c", 1_000, &[("a::f", 2, 600), ("a::g", 1, 100)]);
    let mut wrong = original.to_json();
    wrong["groups"][0]["bytes"] = 601.into();
    assert!(Record::from_json(&wrong).is_err());
    let mut huge = original.to_json();
    huge["groups"][0]["bytes"] = u64::MAX.into();
    huge["groups"][1]["bytes"] = u64::MAX.into();
    assert!(Record::from_json(&huge).is_err());
}

#[test]
fn concurrent_writers_of_one_record_all_succeed_and_leave_a_whole_file() {
    let dir = std::env::temp_dir().join(format!("mono-watch-concurrent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("r/abc.json");
    let text = "x".repeat(1 << 16);
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..32)
            .map(|_| scope.spawn(|| super::write_atomic(&path, &text)))
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().expect("join").err())
            .collect()
    });
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), text);
    let leftovers = std::fs::read_dir(dir.join("r")).expect("dir").count();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(leftovers, 1, "partial files were left behind");
}
