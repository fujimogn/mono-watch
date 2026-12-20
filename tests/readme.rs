use std::io::ErrorKind;
use std::path::Path;

use regex_lite::Regex;

#[test]
fn readme_versions_follow_the_manifest() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md");
    let readme = match std::fs::read_to_string(&path) {
        Ok(readme) => readme,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(error) => panic!("cannot read {}: {error}", path.display()),
    };
    let dependency = concat!(
        env!("CARGO_PKG_VERSION_MAJOR"),
        ".",
        env!("CARGO_PKG_VERSION_MINOR")
    );
    let msrv = env!("CARGO_PKG_RUST_VERSION");
    let versions = Regex::new(
        r#"mono-watch\s*=\s*"(?P<dependency>[^"]+)"|MSRV[ -](?P<msrv>[0-9.]+)|(?P<patch>[0-9]+\.[0-9]+\.[0-9]+)"#,
    )
    .unwrap();
    let mut saw_dependency = false;
    let mut saw_msrv = false;
    for (index, line) in readme.lines().enumerate() {
        let number = index + 1;
        for version in versions.captures_iter(line) {
            if let Some(found) = version.name("dependency") {
                saw_dependency = true;
                assert_eq!(
                    found.as_str(),
                    dependency,
                    "README.md:{number}: use mono-watch = \"{dependency}\" as specified by Cargo.toml"
                );
            } else if let Some(found) = version.name("msrv") {
                saw_msrv = true;
                assert_eq!(
                    found.as_str(),
                    msrv,
                    "README.md:{number}: use the Cargo.toml MSRV {msrv} in the badge"
                );
            } else {
                panic!(
                    "README.md:{number}: use HEAD in repository links or move versioned text to CHANGELOG.md: {line}"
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
