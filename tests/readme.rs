use std::path::Path;

use regex_lite::Regex;

#[test]
fn readme_versions_follow_the_manifest() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md");
    let readme = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let major = env!("CARGO_PKG_VERSION_MAJOR");
    let dependency = format!("{major}.{}", env!("CARGO_PKG_VERSION_MINOR"));
    let msrv = env!("CARGO_PKG_RUST_VERSION");
    let references = Regex::new(concat!(
        r#"mono-watch\s*=\s*"(?P<dependency>[^"]+)"|MSRV[ -](?P<msrv>[0-9.]+)"#,
        r"|(?:github\.com|raw\.githubusercontent\.com)/fujimogn/mono-watch/",
        r"(?:blob/|tree/|releases/tag/|compare/)?(?P<tag>v?[0-9]+\.[0-9]+(?:\.[0-9]+)?)\b",
        r"|\b(?P<number>[0-9]+\.[0-9]+(?:\.[0-9]+)?)\b",
    ))
    .unwrap();
    let release_text = Regex::new(&format!(
        r"(?i)\b(?:mono-watch(?:\s+version)?\s+v?[0-9]+|(?:in|before|after|since|from|as of|through)\s+v?{major})\.[0-9]+\.[0-9]+\b"
    ))
    .unwrap();

    let mut saw_dependency = false;
    let mut saw_msrv = false;
    for (index, line) in readme.lines().enumerate() {
        let line_number = index + 1;
        assert!(
            !release_text.is_match(line),
            "README.md:{line_number}: move version-specific mono-watch history to CHANGELOG.md: {line}"
        );
        for version in references.captures_iter(line) {
            if let Some(found) = version.name("dependency") {
                saw_dependency = true;
                assert_eq!(
                    found.as_str(),
                    dependency,
                    "README.md:{line_number}: use mono-watch = \"{dependency}\" for the Cargo.toml version"
                );
            } else if let Some(found) = version.name("msrv") {
                saw_msrv = true;
                assert_eq!(
                    found.as_str(),
                    msrv,
                    "README.md:{line_number}: use the Cargo.toml MSRV {msrv} in the badge"
                );
            } else if let Some(tag) = version.name("tag") {
                panic!(
                    "README.md:{line_number}: replace the mono-watch URL version {} with HEAD",
                    tag.as_str()
                );
            } else if version
                .name("number")
                .is_some_and(|found| found.as_str() == msrv)
            {
                panic!(
                    "README.md:{line_number}: label Rust {msrv} as the MSRV or omit the redundant version"
                );
            }
        }
    }
    assert!(
        saw_dependency,
        "README.md: add mono-watch = \"{dependency}\" to the library example"
    );
    assert!(saw_msrv, "README.md: add the MSRV {msrv} badge");
}
