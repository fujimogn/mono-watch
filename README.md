# mono-watch

Watch a Rust release executable for unneeded monomorphization copies.

Generic Rust code is copied once per set of type arguments. Most copies are
cheap and wanted; some grow quietly until one function exists in hundreds of
versions. mono-watch reads the finished executable, groups its functions by
name with the type arguments removed, and shows which generic functions have
the most copies and what grew since the merge-base.

It only reports. It never fails a build, so it can sit at the end of a
project check.

In 0.1 the stable interface is the command line and the record JSON (schema
1). The library types may change while the version is 0.x.

![One run reads the executable, groups functions by name, saves a record, and compares it with the merge-base record to print the table](docs/assets/flow-light.svg#gh-light-mode-only)
![One run reads the executable, groups functions by name, saves a record, and compares it with the merge-base record to print the table](docs/assets/flow-dark.svg#gh-dark-mode-only)

## What it watches

- **Copies of one generic function.** `widen::<u8>` and `widen::<u32>` are
  two copies of `widen`. Closures inside them are grouped the same way.
- **Size of the text section** and how much of it belongs to functions.
- **Where the bytes come from**: your own crates, dependencies, `std`, and
  bytes that belong to no function.
- **Change since the merge-base**: the functions that grew most, new
  functions (`[NEW]`), removed ones (`[DEL]`), and growth that is inlined or
  outside any function.

It reads ELF (x86_64 Linux) and Mach-O (arm64 macOS) symbol tables directly.
No external tool and no nightly compiler is needed.

## Example

[`tests/fixtures/example.rs`](tests/fixtures/example.rs) calls one generic
function, `describe`, with five element types and sorts two kinds of slice.
Built with `rustc -O -C codegen-units=1 --crate-name app` (Rust 1.100.1, arm64
macOS) and run with `--own-crates app --top 11`:

```
mono-watch: example (aarch64-apple-darwin, rustc 1.100.1)  no base (no merge-base)
  __text 249,768 B  file 532,152 B  in functions 100.0%
  breakdown: own 3,080 B  deps 71,516 B  std 175,172 B  unattributed 0 B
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
  note: sizes are st_size on ELF (cut at the next symbol) and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines.
```

`app::describe` appears once per type it was called with. The sort functions
from `std` are copied once per element type and comparison, and add up to more
than the program's own code.

## Reading the output

| Line | Meaning |
| --- | --- |
| header | executable name, target, `rustc`, and the base it is compared with |
| `__text` / `.text` | size of the text section, change from the base, file size, share counted as functions |
| `breakdown` | own crates (`--own-crates`), dependencies, `std`/`core`/`alloc`, unattributed bytes |
| `top increases` | functions that grew most since the base; `[NEW]` did not exist there; `[DEL]` counts removed functions |
| `[inlined or unattributed]` | growth of the text section that no function symbol explains |
| `top duplicated` | groups with 2 or more copies, largest total first: total bytes, copies, share of the text section, name |

A group with many copies and a large total is the place to look. Common fixes
are moving the non-generic body into an inner function, taking `&dyn Trait`
instead of `impl Trait`, or reducing the number of types a function is called
with.

Function sizes are `st_size` on ELF, cut at the next symbol, and approximate on
Mach-O (the distance to the next symbol). ELF mapping symbols on aarch64 (`$x`,
`$d`) are not supported yet; reading aarch64 Linux executables is outside the
tested range. Inlined copies are not counted; for that, use
`-Zprint-mono-items` on nightly or `cargo llvm-lines`.

## Usage

```sh
cargo install --git https://github.com/fujimogn/mono-watch
cargo build --release
mono-watch --binary target/release/app --name app \
  --triple "$(rustc -vV | sed -n 's/host: //p')" \
  --rustc "$(rustc -V)" --build-conditions "" \
  --head "$(git rev-parse HEAD)" \
  --base "$(git merge-base HEAD origin/main)" \
  --cache-dir ~/.cache/mono-watch --own-crates app
```

Pass the executable **before it is stripped**. mono-watch needs the symbol
table; a stripped executable is reported as `no function symbols ...
(stripped executable?)` with exit status 2. If your profile sets
`strip = true` or `strip = "symbols"`, build a copy with
`CARGO_PROFILE_RELEASE_STRIP=none`, or point mono-watch at the unstripped file
your packaging step starts from.

| Option | Meaning |
| --- | --- |
| `--binary` | executable to read |
| `--name` | name used in the table and the record path |
| `--triple`, `--rustc`, `--build-conditions` | keep records of different builds apart; put anything that changes code generation (profile settings, `RUSTFLAGS`) in `--build-conditions` |
| `--head` | commit the executable was built from |
| `--base` | commit to compare with, usually the merge-base; without it only absolute values are shown |
| `--cache-dir` | where records are kept, one JSON file per commit |
| `--no-record` | do not save a record (for a dirty tree) |
| `--top`, `--top-increase` | rows in the two lists (default 20 and 5) |
| `--own-crates` | comma-separated crate names counted as your own |
| `--json-out` | also write the record to this path |

Exit status: 0 on success, 2 when the executable cannot be analyzed (one
line on stderr), 64 on a usage error. A record that cannot be written is a
note in the table, not a failure.

Records are compared only when the target, `rustc` and build conditions are
the same, so a toolchain update starts a new series instead of showing a
false change.

## Cost

Analysis of a 10 MB executable with about 10,000 functions takes about 11 ms,
most of it demangling. Built in release, the whole command runs in 0.02-0.03
s. In a project check, the release build of the watched executables costs far
more than the analysis. Conditions and the per-phase numbers are in the
[release notes](docs/release/v0-1-0.md#measured).

## License

Licensed under either of MIT or Apache-2.0, at your option.
