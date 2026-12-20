use super::{Cache, Conditions, Lookup, Record, build_key};
use crate::read::{Analysis, Group};

fn record(conditions: &str, text: u64, groups: &[(&str, u64, u64)]) -> Record {
    let groups: Vec<Group> = groups
        .iter()
        .map(|&(key, copies, bytes)| Group {
            key: key.to_owned(),
            crate_name: "a".to_owned(),
            copies,
            bytes,
        })
        .collect();
    Record::new(
        Conditions::new("app", "aarch64-apple-darwin", "1.100.1", conditions),
        "0123456789abcdef",
        Analysis {
            section: "__text".to_owned(),
            size_source: None,
            text_bytes: text,
            file_bytes: text * 2,
            counted_bytes: groups.iter().map(|g| g.bytes).sum(),
            groups,
        },
    )
}

#[test]
fn json_round_trips() {
    let original = record(
        "profile=release",
        1_000,
        &[("a::f", 2, 600), ("a::g", 1, 100)],
    );
    let back = Record::from_json_str(&original.to_json_string()).expect("parse");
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
    let cache = Cache::new("/cache");
    let conditions =
        |build: &str| Conditions::new("app", "x86_64-unknown-linux-gnu", "1.100.1", build);
    let default = cache.path(&conditions("rustflags="), "abc");
    let native = cache.path(&conditions("rustflags=-Ctarget-cpu=native"), "abc");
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
            .filter_map(|h| h.join().expect("join").err().map(|e| e.to_string()))
            .collect()
    });
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), text);
    let leftovers = std::fs::read_dir(dir.join("r")).expect("dir").count();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(leftovers, 1, "partial files were left behind");
}

/// 0.1 wrote records to this path; 0.2 must find them there.
#[test]
fn the_cache_path_is_the_one_0_1_used() {
    let cache = Cache::new("cache");
    let conditions = Conditions::new(
        "my app",
        "x86_64-unknown-linux-gnu",
        "rustc 1.100.1 (20ddd0171 2026-11-25)",
        "rustflags=",
    );
    let expected: std::path::PathBuf = [
        "cache",
        "x86_64-unknown-linux-gnu",
        "rustc_1.100.1__20ddd0171_2026-11-25_",
        &build_key("rustflags="),
        "my_app",
        "0123abc.json",
    ]
    .iter()
    .collect();
    assert_eq!(cache.path(&conditions, "0123abc"), expected);
}

/// A record written by 0.1.1, byte for byte; 0.2 reads it and writes it back
/// the same.
const RECORD_0_1_1: &str = r#"{"build_conditions":"","build_key":"cbf29ce484222325","counted_bytes":300,"file_bytes":2000,"groups":[{"bytes":200,"copies":2,"crate":"app","key":"app::widen"},{"bytes":100,"copies":1,"crate":"std","key":"std::rt::lang_start"}],"head":"0123abc","name":"app","rustc":"1.100.1","schema":1,"section":".text","text_bytes":1000,"triple":"x86_64-unknown-linux-gnu"}"#;

#[test]
fn a_record_written_by_0_1_1_reads_and_writes_back_the_same() {
    let record = Record::from_json_str(RECORD_0_1_1).expect("0.1.1 record");
    assert_eq!(record.commit, "0123abc");
    assert_eq!(record.conditions.name, "app");
    assert_eq!(record.analysis.groups[0].key, "app::widen");
    assert_eq!(record.analysis.size_source, None);
    assert_eq!(record.to_json_string(), RECORD_0_1_1);
}

#[test]
fn the_cache_stores_and_loads_and_tells_missing_from_unreadable() {
    let dir = std::env::temp_dir().join(format!("mono-watch-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Cache::new(&dir);
    let original = record("c", 1_000, &[("a::f", 2, 600)]);
    let path = cache.store(&original).expect("store");
    assert_eq!(path, cache.path(&original.conditions, &original.commit));
    match cache.load(&original.conditions, &original.commit) {
        Lookup::Found(back) => assert_eq!(back, original),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        cache.load(&original.conditions, "another"),
        Lookup::Missing
    ));
    let mut other_conditions = original.conditions.clone();
    other_conditions.rustc = "1.101.0".to_owned();
    assert!(matches!(
        cache.load(&other_conditions, &original.commit),
        Lookup::Missing
    ));
    std::fs::write(&path, "{").expect("break the record");
    match cache.load(&original.conditions, &original.commit) {
        Lookup::Unreadable { path: at, error } => {
            assert_eq!(at, path);
            assert_eq!(error.kind(), crate::ErrorKind::Record);
            assert_eq!(error.path(), Some(path.as_path()));
            assert!(
                std::error::Error::source(&error).is_some(),
                "the JSON error"
            );
        }
        other => panic!("{other:?}"),
    }
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn a_record_that_is_not_json_or_not_schema_1_is_a_record_error() {
    for text in ["", "{", "[]", r#"{"schema":2}"#] {
        let error = Record::from_json_str(text).expect_err(text);
        assert!(
            error.kind() == crate::ErrorKind::Record,
            "{text}: {error:?}"
        );
    }
    let error = Record::from_json_str(r#"{"schema":2}"#).expect_err("schema 2");
    assert_eq!(error.to_string(), "record schema is not 1");
}

#[test]
fn cache_paths_keep_dot_components_inside_the_cache() {
    for name in ["", ".", ".."] {
        let cache = Cache::new("cache");
        let conditions = Conditions::new(name, name, name, "release");
        let path = cache.path(&conditions, "abc");
        let components: Vec<_> = path.iter().collect();
        assert_eq!(components.len(), 6, "{}", path.display());
        assert!(
            components.iter().all(|part| *part != "." && *part != ".."),
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_cache_path_collision_does_not_select_another_record() {
    let dir =
        std::env::temp_dir().join(format!("mono-watch-cache-collision-{}", std::process::id()));
    let cache = Cache::new(dir);
    let mut stored = record("release", 10, &[("a::f", 1, 10)]);
    stored.conditions.name = "my app".into();
    stored.commit = "feature/a".into();
    let path = cache.store(&stored).expect("store");
    let mut other = stored.conditions.clone();
    other.name = "my_app".into();
    for (conditions, commit) in [(&other, "feature/a"), (&stored.conditions, "feature_a")] {
        assert_eq!(cache.path(conditions, commit), path);
        let Lookup::Unreadable { error, .. } = cache.load(conditions, commit) else {
            panic!("incorrect record was accepted");
        };
        assert!(error.report().contains("record identity"), "{error}");
    }
}

#[test]
fn records_reject_duplicate_group_keys_even_when_the_bytes_add_up() {
    let duplicate = record("release", 15, &[("a::f", 1, 5), ("a::f", 1, 10)]);
    let error = Record::from_json_str(&duplicate.to_json_string()).expect_err("duplicate key");
    assert!(error.to_string().contains("duplicate group key"), "{error}");
}

#[test]
fn writing_skips_a_partial_path_that_another_writer_already_owns() {
    use std::io::Write as _;
    let dir = std::env::temp_dir().join(format!("mono-watch-partial-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("record.json");
    let pid = std::process::id();
    let collision = dir.join(format!("record.json.{pid}.0.partial"));
    std::fs::write(&collision, b"another writer").unwrap();

    let next = std::sync::atomic::AtomicU64::new(0);
    let (fresh, mut file) = super::create_partial(&path, &next).unwrap();
    file.write_all(b"our record").unwrap();
    assert_eq!(fresh, dir.join(format!("record.json.{pid}.1.partial")));
    assert_eq!(std::fs::read(collision).unwrap(), b"another writer");
    drop(file);
    std::fs::remove_file(fresh).unwrap();
}
