<div align="center">

# mono-watch

[![Latest release](https://img.shields.io/github/v/release/fujimogn/mono-watch?logo=github&color=brightgreen)](https://github.com/fujimogn/mono-watch/releases/latest)
[![crates.io](https://img.shields.io/crates/v/mono-watch)](https://crates.io/crates/mono-watch)
[![docs.rs](https://img.shields.io/docsrs/mono-watch)](https://docs.rs/mono-watch)
[![MSRV 1.89](https://img.shields.io/badge/MSRV-1.89-orange?logo=rust)](https://github.com/fujimogn/mono-watch/blob/HEAD/Cargo.toml)
[![Platform: Linux, macOS and Windows](https://img.shields.io/badge/Platform-Linux_%7C_macOS_%7C_Windows-blue)](#supported-systems)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT_OR_Apache--2.0-yellow)](#license)

</div>

Which generic functions are making your Rust binary bigger? mono-watch
shows how many copies of each function your executable contains and how
many bytes they add up to. Compare two builds to see what grew.

## Quick start

<a name="a-minimal-example"></a>

In a Cargo project with a binary named `app`, build without stripping
symbols. On Windows, enable line tables and use `target/release/app.exe`.

```sh
cargo install mono-watch --locked
cargo build --release
mono-watch show target/release/app --own-crates app --scope own --top 3
```

Here is the output for the [example program](https://github.com/fujimogn/mono-watch/blob/HEAD/tests/fixtures/example.rs) on Linux.

```text
mono-watch: app
  base: none
  .text 278,422 B  file 500,416 B  in functions 98.7%
  breakdown: own 3,486 B  other 85,524 B  std 185,725 B  unattributed 3,687 B
  filtered: --scope own  (3 of 437 groups)
  top 3 duplicated (2+ copies, by total size)
       total B  copies   share  name
         2,029       5    0.7%  app::describe
           750       2    0.3%  app::sorted
  note: sizes are st_size on ELF and the PDB procedure length on Windows (both cut at the next symbol), and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines.
```

`total B` adds the bytes of every copy, `copies` counts them, and `share`
is the group's share of the text section. `--scope own` narrows the list to
your code. The breakdown still counts the whole executable.

<a name="see-which-generic-functions-cost-the-most-bytes"></a>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/fujimogn/mono-watch/HEAD/docs/assets/flow-dark.svg">
  <img alt="mono-watch reads supported executables or saved records, groups function copies from executables, and prints a text or JSON report. Track can also save a JSON record for a commit." src="https://raw.githubusercontent.com/fujimogn/mono-watch/HEAD/docs/assets/flow-light.svg">
</picture>

<a name="compare-against-a-base-eg-the-merge-base"></a>
<a name="compare-two-builds-print-json-narrow-the-list"></a>

## Commands

| Command | What it does | Example |
| --- | --- | --- |
| `show` | Inspect one executable. | `mono-watch show target/release/app` |
| `diff` | Compare two executables, two records, or one of each. | `mono-watch diff old/app target/release/app` |
| `track` | Save a record for this commit and optionally compare with a saved base. | `mono-watch track target/release/app --name app --triple "$(rustc --print host-tuple)" --rustc "$(rustc -V)" --build-conditions release --commit "$(git rev-parse HEAD)" --cache-dir records` |

`diff` can compare different build conditions and reports known differences.
`track` matches the target, compiler and build conditions before comparing.
Code size findings are informational. Input and usage errors return a
nonzero exit status. See [how to track against a base](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md#track-a-build).

See the [reference](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md)
for options, JSON output, baseline guidance and run cost.

<a name="read-linux-macos-and-windows-executables-with-no-extra-tool"></a>

## Supported systems

| System | Executable | Notes |
| --- | --- | --- |
| Linux x86_64, aarch64 | ELF | Sizes come from the symbol table. |
| macOS arm64 | Mach-O | Sizes are approximate, based on the distance to the next symbol. |
| Windows x86_64 (MSVC) | PE and its PDB | Build with [line tables](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md#windows). |

These targets are tested on every change. mono-watch reads the symbols
directly and needs neither a nightly compiler nor external tools.

<a name="keep-it-at-the-end-of-a-project-check"></a>

## Reduce large groups

Start with functions that use many bytes across many copies. Move shared
work into a non-generic helper, or consider `&dyn Trait` when dynamic dispatch
fits. Copies inlined everywhere have no separate symbol and are outside
the count. See [how to read the report](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md#reading-the-output).

## As a library

Add `mono-watch = "0.2"` to `[dependencies]` and see the
[API documentation](https://docs.rs/mono-watch).

```rust
use mono_watch::{ReadOptions, analyze_file};
use std::path::Path;

fn main() -> Result<(), mono_watch::Error> {
    let analysis = analyze_file(Path::new("target/release/app"), &ReadOptions::default())?;
    println!("{} bytes of machine code", analysis.text_bytes);
    Ok(())
}
```

## Contributing

Open an issue with the command, target triple, compiler version, and
output. A small program that reproduces the problem helps.

## Security

See [Security](https://github.com/fujimogn/mono-watch/blob/HEAD/SECURITY.md)
to report a vulnerability privately.

## License

Licensed under either MIT or Apache-2.0, at your option.
