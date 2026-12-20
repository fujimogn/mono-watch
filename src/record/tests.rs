use super::{Cache, Conditions, Lookup, Record, build_key};
use crate::test_support::record;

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
    assert!(Record::from_json(wrong).is_err());
    let mut broken = original.to_json();
    broken["counted_bytes"] = 1_001.into();
    assert!(
        Record::from_json(broken)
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
    assert!(Record::from_json(wrong).is_err());
    let mut huge = original.to_json();
    huge["groups"][0]["bytes"] = u64::MAX.into();
    huge["groups"][1]["bytes"] = u64::MAX.into();
    assert!(Record::from_json(huge).is_err());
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
    assert_ne!(path, cache.path(&original.conditions, &original.commit));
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
fn invalid_and_unsupported_records_are_record_errors() {
    for text in ["", "{", "[]", r#"{"schema":2}"#] {
        let error = Record::from_json_str(text).expect_err(text);
        assert!(
            error.kind() == crate::ErrorKind::Record,
            "{text}: {error:?}"
        );
    }
    let error = Record::from_json_str(r#"{"schema":2}"#).expect_err("schema 2");
    assert_eq!(
        error.to_string(),
        "schema 2 record has no valid grouping_rules"
    );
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
    let path = cache.path(&stored.conditions, &stored.commit);
    stored.write_to(&path).expect("legacy record");
    let mut other = stored.conditions.clone();
    other.name = "my_app".into();
    assert!(matches!(
        cache.load(&stored.conditions, &stored.commit),
        Lookup::Found(ref legacy) if legacy == &stored && legacy.grouping_rules().is_none()
    ));
    let mut upgraded = stored.clone();
    upgraded.analysis.grouping_rules = Some(crate::group::GROUPING_RULES);
    assert_ne!(cache.store(&upgraded).unwrap(), path);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        stored.to_json_string()
    );
    assert!(matches!(
        cache.load(&stored.conditions, &stored.commit),
        Lookup::Found(ref current) if current == &upgraded
    ));
    for (conditions, commit) in [(&other, "feature/a"), (&stored.conditions, "feature_a")] {
        assert_eq!(cache.path(conditions, commit), path);
        assert!(matches!(cache.load(conditions, commit), Lookup::Missing));
    }
    std::fs::remove_dir_all(cache.dir).unwrap();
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

#[test]
fn storing_colliding_names_and_commit_labels_keeps_both_records() {
    let dir = std::env::temp_dir().join(format!(
        "mono-watch-distinct-identities-{}",
        std::process::id()
    ));
    let cache = Cache::new(&dir);
    let mut app = record("release", 10, &[("app::a", 1, 10)]);
    app.conditions.name = "my app".into();
    app.commit = "branch/a".into();
    let mut other = app.clone();
    other.conditions.name = "my_app".into();
    other.commit = "branch_a".into();

    let one = cache.store(&app).unwrap();
    let two = cache.store(&other).unwrap();
    assert_ne!(one, two);
    let mut case_only = other.clone();
    case_only.conditions.name.make_ascii_uppercase();
    assert_ne!(cache.store(&case_only).unwrap(), two);
    let mut long = case_only.clone();
    long.conditions.name = "名".repeat(256);
    long.conditions.build_conditions = "flags ".repeat(256);
    let long_path = cache.store(&long).unwrap();
    assert!(long_path.file_name().unwrap().len() < 100);
    for original in [&app, &other, &case_only, &long] {
        assert!(matches!(
            cache.load(&original.conditions, &original.commit),
            Lookup::Found(back) if &back == original
        ));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_record_at_the_requested_path_with_a_different_identity_is_missing() {
    let dir = std::env::temp_dir().join(format!(
        "mono-watch-forced-cache-collision-{}",
        std::process::id()
    ));
    let cache = Cache::new(&dir);
    let mut original = record("release", 10, &[("app::a", 1, 10)]);
    original.analysis.grouping_rules = Some(crate::group::GROUPING_RULES);
    let path = cache.store(&original).unwrap();
    let mut colliding = original.clone();
    colliding.conditions.name.push_str("-other");
    colliding.write_to(&path).unwrap();

    assert!(matches!(
        cache.load(&original.conditions, &original.commit),
        Lookup::Missing
    ));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        colliding.to_json_string()
    );

    assert_eq!(cache.store(&original).unwrap(), path);
    assert!(matches!(
        cache.load(&original.conditions, &original.commit),
        Lookup::Found(back) if back == original
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_current_cache_path_stays_fixed_across_grouping_revisions() {
    let dir = std::env::temp_dir().join(format!("mono-watch-cache-key-{}", std::process::id()));
    let cache = Cache::new(&dir);
    let mut build = record("release", 10, &[("app::f", 1, 10)]);
    build.conditions = Conditions::new("My App", "target", "compiler", "release");
    build.commit = "A/B".into();
    let expected = dir.join("@records-v2").join("my-app-4a070a025ae7052f.json");
    for grouping_rules in [Some(1), None, Some(2)] {
        build.analysis.grouping_rules = grouping_rules;
        assert_eq!(cache.store(&build).unwrap(), expected);
        assert!(matches!(
            cache.load(&build.conditions, &build.commit),
            Lookup::Found(loaded) if loaded == build
        ));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn storing_an_explicit_copy_writes_the_same_record_as_the_cache() {
    let dir = std::env::temp_dir().join(format!("mono-watch-cache-copy-{}", std::process::id()));
    let cache = Cache::new(dir.join("cache"));
    let build = record("release", 10, &[("app::f", 1, 10)]);
    let out = dir.join("copy.json");
    let (stored, copy) = cache.store_with_copy(&build, &out);
    copy.unwrap();
    assert_eq!(
        std::fs::read(stored.unwrap()).unwrap(),
        std::fs::read(out).unwrap()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
