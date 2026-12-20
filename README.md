<div align="center">

# mono-watch

[![Latest release](https://img.shields.io/github/v/release/fujimogn/mono-watch?logo=github&color=brightgreen)](https://github.com/fujimogn/mono-watch/releases/latest)
[![crates.io](https://img.shields.io/crates/v/mono-watch)](https://crates.io/crates/mono-watch)
[![docs.rs](https://img.shields.io/docsrs/mono-watch)](https://docs.rs/mono-watch)
[![MSRV 1.89](https://img.shields.io/badge/MSRV-1.89-orange?logo=rust)](Cargo.toml)
[![Platform: Linux, macOS and Windows](https://img.shields.io/badge/Platform-Linux_%7C_macOS_%7C_Windows-blue)](docs/reference.md#windows)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT_OR_Apache--2.0-yellow)](#license)

</div>

mono-watch reports the unneeded monomorphization copies in a built Rust
executable. Generic code is copied once per set of type arguments; mono-watch
groups the functions of the finished executable by name with the type
arguments removed, and shows which generic functions have the most copies
and what grew since the merge-base.

```console
$ cargo install mono-watch
$ mono-watch show target/release/app --own-crates app --top 3
mono-watch: app
  base: none
  __text 249,768 B  file 532,144 B  in functions 100.0%
  breakdown: own 3,080 B  other 71,516 B  std 175,172 B  unattributed 0 B
  top 3 duplicated (2+ copies, by total size)
       total B  copies   share  name
        11,068       6    4.4%  core::cell::once::OnceCell::try_init
         8,336      63    3.3%  core::ptr::drop_glue
         7,876       7    3.2%  core::slice::sort::unstable::quicksort::quicksort
  note: sizes are st_size on ELF and the PDB procedure length on Windows (both cut at the next symbol), and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines.
```

The breakdown puts the bytes of your own code against everything else, and
the table lists the generic functions with the most bytes over all their
copies. The program is the minimal example further down, built for arm64
macOS.

| System | Executable | Notes |
| --- | --- | --- |
| Linux x86_64, aarch64 | ELF | sizes are `st_size` |
| macOS arm64 | Mach-O | sizes are approximate (the distance to the next symbol) |
| Windows x86_64 (MSVC) | PE and its PDB | the release profile needs line tables ([Windows](docs/reference.md#windows)) |

Each system in the table is tested on every change; other targets are not
tested.

mono-watch is pre-1.0. 0.2 changed the command line (`show`, `diff` and
`track`) and the library API from 0.1; records written by 0.1 are still read.
See [migrating from 0.1](CHANGELOG.md#migrating-from-01).

## See which generic functions cost the most bytes

Most copies are cheap and wanted; some grow quietly until one function
exists in hundreds of versions. mono-watch counts every copy that has a
symbol, sums its bytes per group, and splits the text section into your own
crates, other crates, `std`, and bytes that belong to no function.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/fujimogn/mono-watch/v0.2.1/docs/assets/flow-dark.svg">
  <img alt="mono-watch reads an ELF, Mach-O or PE executable and groups its functions by name with the type arguments removed; show prints the groups, diff and track compare them with another build or a saved record, and every command prints a text table or, with --format json, JSON" src="https://raw.githubusercontent.com/fujimogn/mono-watch/v0.2.1/docs/assets/flow-light.svg">
</picture>

`widen::<u8>` and `widen::<u32>` are two copies of `widen`, and different type instantiations of the same closure stay together.
Distinct closure sites keep their ordinal when the symbol carries one.
A test builds a
[program that calls one generic function with five types](tests/fixtures/example.rs)
with the real `rustc` and checks that all five copies land in one group.

## Compare against a base (e.g. the merge-base)

Each run saves a record for its commit. With `--base`, the table shows the
functions that grew most, new functions (`[NEW]`), removed ones (`[DEL]`),
and growth that no function symbol explains. Records are compared only when
the target, `rustc` and build conditions match, so a toolchain update starts
a new series instead of showing a false change. If you are upgrading from
0.2.0 or earlier, [regenerate the baseline](docs/reference.md#closure-groups-and-older-baselines)
before comparing closure groups.

## Compare two builds, print JSON, narrow the list

- `mono-watch diff OLD NEW` compares two executables, two records, or one of
  each. When they were built with another `rustc` or other settings, it
  still compares and says so. Use `-` for one input to read a JSON record
  from stdin.
- `--format json` prints the whole report as one JSON document, with the
  keys listed in the [reference](docs/reference.md#report-json).
- `--filter <REGEX>` lists only matching function names, and
  `--scope own,std,other` only some classes of crate. The totals always
  count everything.

## Read Linux, macOS and Windows executables with no extra tool

mono-watch reads ELF (x86_64 and aarch64 Linux) and Mach-O (arm64 macOS) symbol tables,
and the PDB beside a Windows executable, directly. No external tool and no
nightly compiler is needed. Windows needs line tables in the release
profile. CodeView assigns numbered names such as `impl$3` and `closure$0`.
Use the [Windows comparison guidance](docs/reference.md#windows) when
source edits can renumber them.

## Keep it at the end of a project check

mono-watch only reports and never fails a build, so it can run after every
check. In 0.2.0, one `track` run on an 8.2 MB executable takes 122.4
million instructions, 28% fewer than 0.1.1
([measured](docs/release/v0-2-0.md#performance)).

### A minimal example

[`tests/fixtures/example.rs`](tests/fixtures/example.rs) calls one generic
function, `describe`, with five element types and sorts two kinds of slice.
Built with `rustc -O -C codegen-units=1 --crate-name app` (Rust 1.100.1, arm64
macOS) and recorded with `track --rustc "$(rustc -V)" --own-crates app --top 11`:

```
mono-watch: example (aarch64-apple-darwin, rustc 1.100.1 (20ddd0171 2026-11-25))
  base: none
  __text 249,768 B  file 532,152 B  in functions 100.0%
  breakdown: own 3,080 B  other 71,516 B  std 175,172 B  unattributed 0 B
  top 11 duplicated (2+ copies, by total size)
       total B  copies   share  name
        11,068       6    4.4%  core::cell::once::OnceCell::try_init
         8,336      63    3.3%  core::ptr::drop_glue
         7,876       7    3.2%  core::slice::sort::unstable::quicksort::quicksort
         7,488       6    3.0%  core::slice::sort::shared::smallsort::small_sort_general
         6,756       3    2.7%  core::slice::sort::stable::quicksort::quicksort
         4,388       3    1.8%  core::slice::sort::stable::drift::sort
         2,348      10    0.9%  core::slice::sort::shared::pivot::median3_rec
         2,108       7    0.8%  core::slice::sort::unstable::ipnsort
         1,968       6    0.8%  rustc_demangle::v0::Printer::print_sep_list
         1,836       7    0.7%  core::slice::sort::unstable::heapsort::heapsort
         1,788       5    0.7%  app::describe
  note: sizes are st_size on ELF and the PDB procedure length on Windows (both cut at the next symbol), and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines.
```

`app::describe` appears once per type it was called with. The sort functions
from `std` are copied once per element type and comparison, and add up to more
than the program's own code. [Reading the output](docs/reference.md#reading-the-output)
explains each line and the usual fixes.

## Quick start

1. Install mono-watch: `cargo install mono-watch`. The development version
   is `cargo install --git https://github.com/fujimogn/mono-watch`. Add
   `RUSTFLAGS="-C target-cpu=native"` to build it for the CPU of the machine
   it runs on.
2. Build your executable in release, unstripped and outside any parent Cargo
   workspace ([why](docs/reference.md#running-it)): `cargo build --release`.
   If your profile strips symbols, build with
   `CARGO_PROFILE_RELEASE_STRIP=none`.
3. Look at it:

   ```sh
   mono-watch show target/release/app --own-crates app
   ```

4. Compare two builds, executables or records alike:

   ```sh
   mono-watch diff old/app target/release/app
   ```

5. Or record every commit and compare it with a base commit's record:

   ```sh
   mono-watch track target/release/app --name app \
     --triple "$(rustc -vV | sed -n 's/host: //p')" \
     --rustc "$(rustc -V)" --build-conditions "" \
     --commit "$(git rev-parse HEAD)" \
     --base "$(git merge-base HEAD origin/main)" \
     --cache-dir ~/.cache/mono-watch --own-crates app
   ```

Pass all of `rustc -V` to `--rustc`: two nightlies share a version number,
and the date and commit keep their records apart. On Windows, see the
[PowerShell example](docs/reference.md#windows). See the
[reference](docs/reference.md) for every option, exit statuses, Windows, and
what a run costs.

## As a library

The same steps are a Rust API ([docs.rs](https://docs.rs/mono-watch)),
`mono-watch = "0.2"` in `[dependencies]`. It reads no environment variable
and no file but those it is given:

```rust
use mono_watch::{Base, Cache, Conditions, ReadOptions, Record, RenderOptions};

let analysis = mono_watch::analyze_file("target/release/app".as_ref(), &ReadOptions::default())?;
let conditions = Conditions::new("app", "x86_64-unknown-linux-gnu", "rustc 1.89.0 (29483883e 2025-08-04)", "");
let record = Record::new(conditions, "0123abc", analysis);
Cache::new("records").store(&record)?;
let mut options = RenderOptions::default();
options.own_crates = vec!["app".to_owned()];
print!("{}", mono_watch::render_text(&record, Base::NotGiven, &options));
```

Errors are one `mono_watch::Error`; `report()` gives the one line the
command prints.

## Contributing

Open an issue with the command you ran, the target triple, the `rustc`
version, and the table or the error message. A wrong group or size is easiest
to fix with a small program that reproduces it.

## Security

See [Security](SECURITY.md) to report a vulnerability privately.

## License

Licensed under either of MIT or Apache-2.0, at your option.
