<div align="center">

# mono-watch

[![Latest release](https://img.shields.io/github/v/release/fujimogn/mono-watch?logo=github&color=brightgreen)](https://github.com/fujimogn/mono-watch/releases/latest)
[![crates.io](https://img.shields.io/crates/v/mono-watch)](https://crates.io/crates/mono-watch)
[![docs.rs](https://img.shields.io/docsrs/mono-watch)](https://docs.rs/mono-watch)
[![MSRV 1.89](https://img.shields.io/badge/MSRV-1.89-orange?logo=rust)](https://github.com/fujimogn/mono-watch/blob/HEAD/Cargo.toml)

</div>

**Find the generic functions that make your Rust binary bigger.**

You write a generic function once, and the compiler can make a copy for
each type you call it with. The source alone gives you little sense of
how many copies survive in the executable or how much space they take.

mono-watch counts those copies and adds up their bytes. Compare two builds
to see how much each group grew or shrank.

## Quick start

<a name="a-minimal-example"></a>

In a Cargo project with a binary named `app`, build without stripping
symbols. On Windows, enable
[line tables](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md#windows)
and use `target/release/app.exe`.

```sh
cargo install mono-watch --locked
cargo build --release
mono-watch show target/release/app --own-crates app --scope own --top 3
```

An excerpt from the Linux report for the [example program](https://github.com/fujimogn/mono-watch/blob/HEAD/tests/fixtures/example.rs) follows.

```text
mono-watch: app
  .text 278,422 B  file 500,416 B  in functions 98.7%
  top 3 duplicated (2+ copies, by total size)
       total B  copies   share  name
         2,029       5    0.7%  app::describe
           750       2    0.3%  app::sorted
```

`describe` takes 2,029 bytes across five copies, or 0.7% of the machine
code. `--scope own` shows only your functions in the list.

## Reduce the copies

Start with a group that takes many bytes. The example's `describe` only
needs each item's `Debug` implementation. Change its argument from
`&[T]` to `&[&dyn Debug]` and [pass item references](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md#compare-a-change)
so every call shares one body. Save the old executable as `old/app` and
rebuild. Then compare the two binaries.

```sh
mono-watch diff old/app target/release/app --own-crates app --scope own --format json
```

Here is the `changes` entry for `app::describe` in a shorter form.

```text
app::describe
  copies: 5 -> 1
  bytes:  2029 -> 422
  delta:  -1607 B
```

## How it works

mono-watch groups function symbols by name with type arguments removed.
A copy inlined everywhere has no separate symbol and is outside the count.

<a name="see-which-generic-functions-cost-the-most-bytes"></a>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/fujimogn/mono-watch/HEAD/docs/assets/flow-dark.svg">
  <img alt="The Rust source has one describe function. The executable has copies for u8, u32, f64, &amp;str and (u8, char). mono-watch groups the five copies as app::describe for 2,029 bytes total." src="https://raw.githubusercontent.com/fujimogn/mono-watch/HEAD/docs/assets/flow-light.svg">
</picture>

<a name="compare-against-a-base-eg-the-merge-base"></a>
<a name="compare-two-builds-print-json-narrow-the-list"></a>

## Commands

Inspect a build, compare two builds, or save a baseline for later.

| Command | What it does | Example |
| --- | --- | --- |
| `show` | Inspect one executable. | `mono-watch show target/release/app` |
| `diff` | Compare two executables, two records, or one of each. | `mono-watch diff old/app target/release/app` |
| `track` | Save a record for a commit. | [`mono-watch track …`](#track-a-build) |

<a name="keep-it-at-the-end-of-a-project-check"></a>

### Attribute methods by trait

If a qualified method appears under a standard-library type, use the
trait view to see which crate defines its trait. For example, methods of
Serde's `DeserializeSeed` on `PhantomData` can appear under `serde_core`.

```sh
mono-watch show target/release/app --crate-attribution trait --format json
```

You can also select this view with `diff` and `track`. JSON reports include
`crate_attribution` only when you explicitly select a mode. Run
`mono-watch --help` for a link to the JSON field reference.

### Track a build

Run in your Git checkout to save this build. Use `--base` to compare with a
record from the same target, compiler and build settings.

```sh
mono-watch track target/release/app --name app --triple "$(rustc --print host-tuple)" \
  --rustc "$(rustc -V)" --build-conditions release \
  --commit "$(git rev-parse HEAD)" --cache-dir records
```

A comparison says whether the baseline came from an executable or a record.
If the saved grouping rules are unknown or differ, the report still gives
the change in total code size. Re-record both executables with the same
mono-watch version to compare individual functions.

See the [reference](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md)
for report fields and options, or the
[migration guide](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/migrate-to-0-3-1.md)
if your scripts read the JSON.

<a name="read-linux-macos-and-windows-executables-with-no-extra-tool"></a>

## Supported systems

| System | Executable | Notes |
| --- | --- | --- |
| Linux x86_64, aarch64 | ELF | Sizes come from the symbol table. |
| macOS arm64 | Mach-O | Sizes are approximate, based on the distance to the next symbol. |
| Windows x86_64 (MSVC) | PE and its PDB | Build with [line tables](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md#windows). |

These targets are tested on every change. Stable Rust is enough.

## As a library

Add `mono-watch = "0.3"` to `[dependencies]`. See the [Rust API](https://docs.rs/mono-watch).

```rust
use mono_watch::{ReadOptions, analyze_file};
use std::path::Path;

fn main() -> Result<(), mono_watch::Error> {
    let analysis = analyze_file(Path::new("target/release/app"), &ReadOptions::default())?;
    println!("{} bytes of machine code", analysis.text_bytes);
    Ok(())
}
```

The `track` command checks both the cache and `--record-out` before
writing any record. Use separate paths for the executable and records.
On Windows this check compares canonical paths and may miss hard links
or other aliases with different canonical paths.

## Contributing

Open an issue with the command, target, compiler and output.

## Security

See [Security](https://github.com/fujimogn/mono-watch/blob/HEAD/SECURITY.md)
to report a vulnerability privately.

## License

Licensed under either MIT or Apache-2.0, at your option.
