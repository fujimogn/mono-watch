# Changelog

All notable changes to mono-watch are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the versions
follow [Semantic Versioning](https://semver.org/) (before 1.0, a minor
version may break the command line and the library).

## [Unreleased]

## [0.3.3] - 2026-12-30

### Fixed

- Reject a cache or explicit record output that targets the input executable
  before writing any record.

## [0.3.2] - 2026-12-27

### Added

- Report a Rust compiler version in JSON when the readable metadata agrees
  on one version. This partial observation is separate from the explicit
  build conditions in saved records (#22).

### Changed

- Link directly to the report JSON field reference from `show`, `diff`,
  and `track` help, and explain how `groups[].bytes` is counted (#20).
- Refresh locked dependencies and the CI cache action. Check formatting
  on stable Rust.

## [0.3.1] - 2026-12-20

### Added

- Select crate attribution by the defining trait in `show`, `diff`,
  and `track` with `--crate-attribution trait` (#19). Default output and
  saved records keep their existing attribution. See the
  [migration guide](docs/migrate-to-0-3-1.md).
- Find the report JSON field reference directly from CLI help (#20).

## [0.3.0] - 2026-12-20

### Fixed

- Keep baselines for different executable names or commit labels from being
  used in place of one another, even when their old cache paths were identical.
- Show the total code-size change when the saved builds used different or
  unknown grouping rules. Re-record both builds to compare individual groups.

### Changed

- Report whether a baseline came from an executable or a saved record, and
  show when a function's crate attribution changed.
- Write schema 2 reports and new CLI records. Earlier records still open.
  If a script reads JSON, or if you share a cache with an older version,
  see the [migration guide](docs/migrate-to-0-3.md).

## [0.2.2] - 2026-12-20

### Changed

- Rewrite the README around a build, a size report, and a measured example
  of reducing generic copies.
- Skip runs of discarded type-argument brackets and reuse owned Windows
  PDB bytes for contiguous streams.
- Share JSON writing between reports and saved records. CLI behavior,
  public Rust interfaces, and report and record formats stay compatible
  with 0.2.1.

## [0.2.1] - 2026-12-20

### Fixed

- Preserve Rust v0 closure ordinals in group keys (#15). Distinct sites
  now count separately, and type instantiations of a single site still
  group together. This can change group names and counts. The record and
  report schemas are unchanged. Regenerate old baselines
  before comparing closure groups, as described in the
  [reference](docs/reference.md#closure-groups-and-older-baselines).
- Exit quietly with status 0 when the stdout reader closes the pipe
  (#14). Other stdout errors produce a diagnostic and status 1.
- Load a saved baseline before replacing the record for the same commit,
  verify the cached record's identity, and reject duplicate group keys.
- Keep dot-only cache components inside the chosen directory and create
  temporary output files exclusively.
- Match Windows PDBs by GUID and link age, skip embedded network and
  device paths, and try the next automatic candidate after a failed read.
  Aliases at the same address pick a deterministic name. Some Windows
  group names and counts can change even when the executable is unchanged.
- Preserve native paths on the command line, escape control characters in
  text report names, and count symbols that only resemble Mach-O labels.

### Changed

- Read one `diff` record from stdin with `-`.
- Empty `--name`, `--commit` and `--base` values are usage errors (status 2).
  An empty `--triple` or `--rustc` now becomes an underscore directory in
  the cache. If those options were empty in an older baseline, record it
  again under 0.2.1 when `track` reports `base: missing`.
- Add `Record::write_to_paths` to serialize one record for multiple destinations.
- Update `object` to 0.41.1, with the same MSRV of Rust 1.89.

## [0.2.0] - 2026-12-19

The command line and the library API change without a deprecation period;
see [Migrating from 0.1](#migrating-from-01). Records (schema 1) written by
0.1 are read unchanged.

### Added

- Commands: `show <FILE>` for one executable, `diff <OLD> <NEW>` for two
  executables or records, and `track <FILE>`, the 0.1 behavior (#1).
  `help <command>` and `<command> --help` print the options of one command.
- `--format json` prints a report as one JSON document (format
  `mono-watch-report`, schema 1); its keys are listed in the reference (#3).
- `--filter <REGEX>`, `--scope own,std,other` and `--std-crates` narrow the
  lists; the totals still count everything, and the report says how it was
  narrowed (#2).
- `diff` across other build conditions says so (`conditions differ: ...`)
  in the text and in `base.conditions_differ` (#4).
- Linux aarch64 is read and tested on every change (#6).
- A PowerShell example, and how to build unstripped or for the local CPU
  (#8).
- CI on Linux x86_64, Linux aarch64, macOS arm64, Windows x86_64 and the
  MSRV (#9).

### Changed

- Exit statuses follow Cargo and clap: 1 when an input cannot be read or
  analyzed, 2 on a usage error. A usage error prints one line and
  `For more information, try '--help'.` instead of the whole usage.
- The base of a report is on its own line: `base <commit>`, `base: none`,
  `base: missing (<commit>)`, `base: unreadable (<commit>): <reason>` (#5).
- The heading writes `rustc` once when given all of `rustc -V`.
- The breakdown's `deps` is now `other`.
- The library: errors are an opaque `Error` (`kind()`, `path()`, `report()`,
  and the cause in `source()`) instead of `String`, `ErrorKind` and the option types are
  `#[non_exhaustive]`, `analyze_file` takes `&ReadOptions`, and names in
  `TextSection` and `Function` are borrowed from the file (#7, #10).
- A record that is not valid JSON is reported as
  `record is not valid JSON: <reason from serde_json>`.
- On Windows, only procedure and public records of the PDB are parsed:
  43% fewer instructions for one run, the same output (#11).
- Group keys of v0 symbols come from a demangler that skips the type
  arguments the key drops (#13), and the brace rewrites of a name are one
  byte pass (#12): with the borrowed names (#10), one `track` run takes
  about 28% fewer instructions on Linux than 0.1.1.
- The crate on crates.io holds the library and the command only; the tests
  that read fixtures run from the repository, not from the package.

### Fixed

- AArch64 ELF mapping symbols (`$x`, `$d`) no longer end the function they
  are in (#6).

### Migrating from 0.1

| 0.1 | 0.2 |
| --- | --- |
| `mono-watch --binary <path> ...` | `mono-watch track <path> ...` |
| `--head <commit>` | `--commit <commit>` |
| `--json-out <path>` | `--record-out <path>` |
| exit status 2 when an input cannot be analyzed, 64 on a usage error | 1 and 2 |
| `deps` in the breakdown | `other` |
| errors as `String` | `mono_watch::Error`; `report()` gives the one line |
| `analyze_file(path)` | `analyze_file(path, &ReadOptions)` |
| `render`, `Baseline` | `render_text` or `render_json`, `Base` |
| `build_key`, `cache_path`, `write_atomic` | `Conditions::build_key`, `Cache::path`, `Cache::store` |
| `group_key`, `crate_of` | no longer public; `Group::key` and `Group::crate_name` |

The `rustc` value is part of a record's path. Pass the same `--rustc` value
as with 0.1 and the series goes on; switch from the version alone to all of
`rustc -V` and the first run finds no base record (`base: missing`).

## [0.1.1] - 2026-12-19

### Added

- Windows (`x86_64-pc-windows-msvc`): function names and lengths from the
  PDB beside the executable.
- `--help`, `--version`, `--option=value`, and `SECURITY.md`.

### Changed

- About 29% fewer instructions for one run, with the same output.
- MSRV 1.89.

## [0.1.0] - 2026-12-19

### Added

- First public version: ELF (x86_64) and Mach-O (arm64), groups of generic
  copies, a breakdown of the text section, one JSON record per commit and a
  comparison with the merge-base.

[Unreleased]: https://github.com/fujimogn/mono-watch/compare/v0.3.3...HEAD
[0.3.3]: https://github.com/fujimogn/mono-watch/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/fujimogn/mono-watch/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/fujimogn/mono-watch/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/fujimogn/mono-watch/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/fujimogn/mono-watch/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/fujimogn/mono-watch/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/fujimogn/mono-watch/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/fujimogn/mono-watch/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/fujimogn/mono-watch/releases/tag/v0.1.0
