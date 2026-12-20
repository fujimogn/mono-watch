pub(crate) mod rng;

use crate::analysis::{Analysis, Group};
use crate::record::{Conditions, Record};

pub(crate) fn record(conditions: &str, text: u64, groups: &[(&str, u64, u64)]) -> Record {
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
            grouping_rules: None,
            section: "__text".to_owned(),
            size_source: None,
            text_bytes: text,
            file_bytes: text * 2,
            counted_bytes: groups.iter().map(|g| g.bytes).sum(),
            groups,
        },
    )
}
