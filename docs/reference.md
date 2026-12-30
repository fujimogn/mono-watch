# mono-watch reference

How to read the table, every option, Windows, and what a run costs. The
[README](../README.md) has the short version.

mono-watch measures its own release binary in [Linux CI](https://github.com/fujimogn/mono-watch/actions/workflows/ci.yml) and reports size changes in the job summary.

## Reading the output

### Example report

[This example program](../tests/fixtures/example.rs) calls one generic
function, `describe`, with five types and sorts two kinds of slice. Build it
from the repository root, then save a record and report the eleven largest
duplicate groups:

```sh
rustc -O -C codegen-units=1 --crate-name app tests/fixtures/example.rs -o example
mono-watch track example --name example --triple "$(rustc --print host-tuple)" \
  --rustc "$(rustc -V)" --build-conditions "-O -C codegen-units=1" \
  --commit "$(git rev-parse HEAD)" --cache-dir records --own-crates app --top 11
```

```text
mono-watch: example (x86_64-unknown-linux-gnu, rustc 1.100.1 (20ddd0171 2026-11-25))
  base: none
  .text 277,974 B  file 4,546,320 B  in functions 98.7%
  breakdown: own 3,376 B  other 85,524 B  std 185,407 B  unattributed 3,667 B
  top 11 duplicated (2+ copies, by total size)
       total B  copies   share  name
        14,712       5    5.3%  core::cell::once::OnceCell::try_init
         6,787       5    2.4%  core::slice::sort::unstable::quicksort::quicksort
         6,755       4    2.4%  core::slice::sort::shared::smallsort::small_sort_general
         6,282      55    2.3%  core::ptr::drop_glue
         5,566       2    2.0%  core::slice::sort::stable::quicksort::quicksort
         3,436       2    1.2%  core::slice::sort::stable::drift::sort
         2,029       5    0.7%  app::describe
         1,914       2    0.7%  alloc::collections::btree::map::IntoIter::dying_next
         1,869       6    0.7%  rustc_demangle::v0::Printer::print_sep_list
         1,649       2    0.6%  core::slice::sort::shared::smallsort::sort8_stable
         1,486       7    0.5%  core::slice::sort::shared::pivot::median3_rec
  note: sizes are st_size on ELF and the PDB procedure length on Windows (both cut at the next symbol), and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines.
```

| Line | Meaning |
| --- | --- |
| header | executable name, target and `rustc`, then the base: `base <commit>`, or `base: none`, `base: missing (<commit>)` or `base: unreadable (<commit>): <reason>` when there is nothing to compare with |
| `__text` / `.text` | size of the text section, change from the base, file size, share counted as functions |
| `breakdown` | own crates (`--own-crates`), other crates, `std`/`core`/`alloc` (and `--std-crates`), unattributed bytes |
| `filtered` | shown only with `--scope` or `--filter`: how the lists were narrowed and how many groups are listed; the lines above it still count everything |
| `top increases` | functions that grew most since the base; `[NEW]` did not exist there; `[DEL]` counts removed functions |
| `[inlined or unattributed]` | growth of the text section that no function symbol explains |
| `top duplicated` | groups with 2 or more copies, largest total first: total bytes, copies, share of the text section, name |

A group with many copies and a large total is the place to look. Common fixes
are moving the non-generic body into an inner function, taking `&dyn Trait`
instead of `impl Trait`, or reducing the number of types a function is called
with.

Function sizes are `st_size` on ELF, cut at the next symbol, and approximate on
Mach-O (the distance to the next symbol). On aarch64 ELF, the mapping symbols
the assembler puts inside functions (`$x` where code starts, `$d` at a
literal pool) are neither functions nor where one ends, so a function keeps
its whole `st_size`. Linux x86_64 and aarch64, macOS arm64 and Windows x86_64
are each tested on every change, with the same program and the same expected
copies.

A function that the compiler inlined everywhere has no symbol of its own, so
its copies are outside every count in the table; their bytes show up inside
the functions that call them, and growth from them appears as
`[inlined or unattributed]`. To count them, use `-Zprint-mono-items` on
nightly or `cargo llvm-lines`.

A comparison labels its baseline with `base source`. If its grouping rules
are unknown or differ, a `grouping rules` line explains why per-function
changes are omitted. The `crate changed` rows show changes in attribution,
including changes with no byte delta. `--top-increase` limits those rows,
and the report counts any rows it omits.

## Closure groups and older baselines

Rust v0 symbols carry a closure ordinal. Since 0.2.1, two sites in the
same function appear as `app::run::{closure#0}` and
`app::run::{closure#1}`. Different type instantiations of one site still
count together. Names that provide no ordinal, such as legacy Rust
symbols, still appear as `{closure}`.

Records written before grouping rules were recorded still open. The report
shows their grouping as unknown and still shows the text section difference.
To compare individual functions, use the same mono-watch version to analyze
both executables or re-record them. If an executable is unavailable, keep
the older record for the text section comparison. See the
[0.3 migration guide](migrate-to-0-3.md) for the cache and JSON changes.

### Compare a change

To reproduce the README comparison, copy [the example](../tests/fixtures/example.rs)
to a Cargo project's `src/main.rs` and name the binary `app`.
Build it with `cargo build --release` and save the executable as
`old/app`. Change the signature to use the shared `Debug` interface:

```rust
fn describe(items: &[&dyn std::fmt::Debug]) -> String {
```

Keep the function body. In each call, pass a reference to every element,
with the original element types. For example, use
`describe(&[&1u8, &2u8])` and `describe(&[&(1u8, 'x')])`. Build again
with the same compiler and profile. Extract the changed group from the JSON:

```sh
mono-watch diff old/app target/release/app --own-crates app --scope own --format json |
  jq -r '.changes[] | select(.key == "app::describe") |
    .key, "  copies: \(.before_copies) -> \(.after_copies)",
    "  bytes:  \(.before_bytes) -> \(.after_bytes)", "  delta:  \(.delta) B"'
```

Moving type-independent work into a non-generic helper is another option
when keeping static dispatch matters. Compare both the group and the full
text section, since a change can move code to other functions.

## Running it

Install with `cargo install mono-watch --locked`. To build the development
version, use `cargo install --git https://github.com/fujimogn/mono-watch`.
Set `RUSTFLAGS="-C target-cpu=native"` if you want that build optimized
for the CPU where you will run it.

Build the executable outside any parent Cargo workspace (or give it its own
`[workspace]` table). Inside a parent workspace, `cargo build` joins that
workspace: the executable lands in the parent's `target` directory and is
built with the parent's profile and lock, not the ones you meant to watch.

Pass the executable **before it is stripped**. mono-watch needs the symbol
table; a stripped executable is reported as `no function symbols ...
(stripped executable? build with CARGO_PROFILE_RELEASE_STRIP=none)` with exit status 1. If your profile sets
`strip = true` or `strip = "symbols"`, build a copy with
`CARGO_PROFILE_RELEASE_STRIP=none`, or point mono-watch at the unstripped file
your packaging step starts from.

| Exit status | When | stderr |
| --- | --- | --- |
| 0 | success, including `diff` across other build conditions, or the stdout reader closed its pipe | nothing, or `mono-watch: note: ...` lines |
| 1 | an input cannot be read or analyzed, a record output matches the input executable or cannot be checked, or writing stdout fails | `mono-watch: <file or name>: <reason>` or `mono-watch: cannot write stdout: <reason>`, one line |
| 2 | a usage error (unknown option, missing value, ...) | `mono-watch: <reason>`, then `For more information, try '--help'.` |

These are the statuses Cargo and clap-based tools use. Before saving any
record, `track` checks the automatic cache path (unless `--no-record` is set)
and any explicit `--record-out`. A match with the input executable, or an
I/O error that prevents checking a match, exits with status 1. A new output
path is allowed. Unix compares file identities. On Windows, the check
compares canonical paths and may miss hard links or aliases that keep
different canonical paths. Other record write errors are reported as notes.
The paths are checked once before saving. Do not replace or redirect an output directory while `track` is running.

`track --base` looks up records only when the target, `rustc` and build
conditions are the same, so a toolchain update starts a new series instead of showing a
false change.

### Track a build

Run from the project checkout after building its release executable. Save
the base build the same way in the same cache before comparing.

```sh
mono-watch track target/release/app --name app \
  --triple "$(rustc --print host-tuple)" \
  --rustc "$(rustc -V)" --build-conditions release \
  --commit "$(git rev-parse HEAD)" \
  --base "$(git merge-base HEAD origin/main)" \
  --cache-dir records --own-crates app
```

Pass the full `rustc -V` line to preserve the commit and date that
distinguish two nightlies of the same version. Use a build-conditions value
that describes any flags or profile settings that can change the code.
If you change how you describe the compiler or build flags, recreate the
base record with the same values.

## Configuration

mono-watch is configured only by what its caller passes: command-line
options, or arguments when it is used as a library. It reads no environment
variable and no configuration file. A tool that runs in many repositories
should not pick up settings from wherever it happens to run, and a record
should be explained entirely by the command that made it. If a repository
keeps its settings in a file, the caller reads that file and passes the
values; for example, a build tool can read its own configuration file and
turn it into these options.

### Commands

| Command | Reads | Writes |
| --- | --- | --- |
| `mono-watch show <FILE>` | one executable | nothing |
| `mono-watch diff <OLD> <NEW>` | two executables or record JSON files, in any mix. Use `-` for one record from stdin, or `./-` for a file named `-` | nothing |
| `mono-watch track <FILE> ...` | one executable, and the base record from the cache | the record of the commit to the cache |

`diff` reads a file as a record JSON when its first character that is not
white space is `{`, and as an executable otherwise. A record is what `track`
writes to the cache or to `--record-out`.

`diff` compares two records even when they were built under different
conditions (another target, `rustc` or build conditions), since comparing
before and after a toolchain update, or two profiles, is what it is for. It
names every condition that differs, in the text
(`conditions differ: rustc 1.99.0 -> rustc 1.100.1`) and in the JSON
(`base.conditions`, `base.conditions_differ`). An executable records no
conditions, so a `diff` that involves one says `conditions: not known`.
`track` compares only records built under the same conditions; a record
built otherwise is `base: missing`.

### Options of every command

| Option | Default | Meaning |
| --- | --- | --- |
| `-n`, `--top <n>` | 20 | rows in the list of duplicated functions; 0 shows all |
| `--top-increase <n>` | 5 | row limit for the increases and crate-change lists; 0 shows all |
| `--own-crates <a,b>` | none | comma-separated crate names counted as your own (`-` is read as `_`); without it your code is counted as other |
| `--std-crates <a,b>` | none | crates counted as `std` besides `core`, `alloc` and `std`, such as `rustc_demangle`, which the standard library links in (`-` is read as `_`); a crate given to both this and `--own-crates` counts as `std` |
| `--scope <own,std,other>` | all three | which classes of crate the tables and the JSON list |
| `--filter <regex>` | none | list only functions whose name (the group key, such as `app::describe`) matches this regular expression ([`regex-lite` syntax](https://docs.rs/regex-lite/0.1/regex_lite/#syntax), the `regex` syntax with `\w`, `\d`, `\s` and case folding ASCII only; literals and `.` match any character; unanchored, so use `^app::` for a prefix) |
| `--format <format>` | `text` | `text` for the table, `json` for the [report JSON](#report-json) |
| `--crate-attribution <mode>` | `type` | attribution by the self type's crate or the trait's defining crate |
| `--help`, `-h` | | print the usage of the command and exit 0 |
| `--version`, `-V` | | print `mono-watch <version>` and exit 0 |

The default uses the crate already associated with the group. In trait mode,
a qualified name such as `<core::marker::PhantomData as serde_core::de::DeserializeSeed>::deserialize`
is attributed to `serde_core`, the crate that defines the trait. The trait
view preserves the recorded crate for ordinary paths and displays unknown
crates as `?` (class `other`). The selected view drives the crate breakdown,
scope and change rows. The filter still matches the function key. Saved
records use the original attribution in both modes.
Some spellings that do not expose a qualified trait path retain their
recorded crate, such as legacy `module::<impl Trait for Type>::method`
names or CodeView-style `impl$N` names. When the trait's crate is unknown,
as in `<app::Type as Trait>::run`, the report shows `?`.

### `show` and `diff`

| Option | Default | Meaning |
| --- | --- | --- |
| `--pdb <path>` (`show`) | see [Windows](#windows) | the PDB of a Windows executable |
| `--pdb-old <path>`, `--pdb-new <path>` (`diff`) | see [Windows](#windows) | the PDB of OLD or NEW when it is a Windows executable |

### `track`

| Option | Required | Default | Meaning |
| --- | --- | --- | --- |
| `<FILE>` | yes | | executable to read (unstripped) |
| `--name <name>` | yes | | name used in the table and the record path |
| `--triple <triple>` | yes | | target triple; records of different triples are kept apart |
| `--rustc <version>` | yes | | all of `rustc -V`, such as `rustc 1.100.1 (20ddd0171 2026-11-25)`; records of different toolchains are kept apart |
| `--build-conditions <text>` | yes | | anything else that changes code generation (profile settings, `RUSTFLAGS`); may be empty; records of different conditions are kept apart |
| `--commit <commit>` | yes | | commit the executable was built from |
| `--cache-dir <dir>` | yes | | where records are kept, one JSON file per commit |
| `--base <commit>` | no | none | commit whose record to compare with (for a branch, the merge-base is a common choice); without it only absolute values are shown |
| `--no-record` | no | records are saved | skip the automatic cache write; still write an explicit `--record-out` |
| `--record-out <path>` | no | none | also write the record to this path, which must differ from the input executable |
| `--pdb <path>` | no | see [Windows](#windows) | the PDB of a Windows executable |

A value can follow its option (`--name app`) or be joined to it with `=`
(`--name=app`); a value may start with `-`, as in
`--build-conditions "--cfg tokio_unstable"`. After `--` every argument is a
file. An unknown command or option, a wrong number of files, a missing
value, a missing required option, an option given twice, or an option name
in the place of a value (`--name --top 3`, most likely a value left out) is a
usage error (exit status 2). `--help` and `--version` count only where an
option is expected.

### From 0.1

0.2 replaced the 0.1 command line; the 0.1 form is a usage error.

| 0.1 | 0.2 |
| --- | --- |
| `mono-watch --binary <path> ...` | `mono-watch track <path> ...` |
| `--head <commit>` | `--commit <commit>` |
| `--json-out <path>` | `--record-out <path>` |
| exit status 2 when an input cannot be analyzed, 64 on a usage error | 1 and 2, as Cargo and clap |
| a heading of `rustc rustc 1.x` when given the whole `rustc -V` | `rustc` once |

Records written by 0.1 or 0.2 (schema 1) can still be read from the older
cache layout. New CLI records use schema 2 and keep the grouping rules.

From Rust, the same inputs are arguments: `analyze_file` (or `analyze` and
`analyze_pe` for bytes already read) takes the executable and `ReadOptions`,
`Cache::new` takes the record directory, `Conditions::new` takes the name,
triple, `rustc` version and build conditions, and `render_text` takes the
record, the `Base` to compare with and `RenderOptions`. Every error is a
`mono_watch::Error`: its `Display` is this error's own step, and `report()`
(or walking `source()`) gives the one-line reason the command line prints. Nothing is read from the environment here either.

The build of the executable is configured outside mono-watch, by its caller:
on Windows the release profile needs line tables (see [Windows](#windows)),
and on every system the executable must not be stripped.

Some things are fixed and cannot be changed by any option: how functions are
grouped and sized, the record format (JSON), and that mono-watch
only reports and never fails a build because of what it finds. If you need
one of these to change, please open an issue describing the case.

## Report JSON

`--format json` writes the report as one JSON object on one line on stdout,
for every command. Notes that the text report would show (a record that
could not be saved) go to stderr, so stdout is always one JSON document.
Errors are the same as with text: one line on stderr and exit status 1.

The JSON lists every group and every comparable change. `--top` and
`--top-increase` shape only the text tables. An empty `changes` array means
the comparable groups did not change. A null `changes` means no group
comparison was made. A baseline can still provide `base.text_delta` when
its grouping rules are unknown or differ from the target's.

The format is `mono-watch-report`, schema 2. Within a schema, keys
are never removed or changed in meaning or type. Readers should tolerate
additional keys. The record JSON written by `track` is a
separate format. Use `--record-out` to save it for another comparison.

An explicit `--crate-attribution` adds the string `crate_attribution`.
The fields below describe the selected view. Omitting the flag leaves the
field absent. Explicit `type` changes only the presence of the field.

### Report JSON keys

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | always `mono-watch-report` |
| `schema` | number | 2 |
| `crate_attribution` | string, optional | `type` or `trait` when explicitly selected |
| `target` | object | the executable or record reported on |
| `target.name` | string | `--name`, or the file name for `show` and `diff` |
| `target.triple` | string or null | `--triple`; null when not known (an executable read by `show` or `diff`) |
| `target.rustc` | string or null | `--rustc`; null when not known |
| `target.detected_rustc` | object, optional | one Rust compiler version observed in the target's readable metadata |
| `target.detected_rustc.version` | string | compiler version, including a pre-release suffix when present |
| `target.detected_rustc.source` | string | `dwarf` or `elf-comment` |
| `target.build_conditions` | string or null | `--build-conditions`; null when not known |
| `target.build_key` | string or null | a stable identifier for the build conditions, also used by the legacy cache layout; null when not known |
| `target.commit` | string or null | `--commit`, or the commit of a record; null for an executable |
| `target.grouping_rules` | number or null | grouping revision, or null when unknown |
| `target.section` | string | `.text` (ELF, PE) or `__text` (Mach-O) |
| `target.size_source` | string or null | how function sizes were measured: `symbol-size` (ELF), `next-symbol` (Mach-O, approximate) or `pdb-length` (Windows); null for a record, which does not keep it |
| `target.text_bytes` | number | size of the text section |
| `target.file_bytes` | number | size of the file |
| `target.counted_bytes` | number | bytes counted as functions; never above `text_bytes` |
| `breakdown` | object | the text section split by where the code comes from; the four numbers add up to `target.text_bytes` |
| `breakdown.own` | number | groups of `--own-crates` |
| `breakdown.std` | number | `std`, `core`, `alloc` and `--std-crates` |
| `breakdown.other` | number | every other crate, and symbols that are not Rust |
| `breakdown.unattributed` | number | bytes no counted function owns |
| `breakdown.own_given` | boolean | whether `--own-crates` was given; without it `own` is 0 and your code is in `other` |
| `base` | object | what the report is compared with |
| `base.status` | string | `found`, `missing` (no record for the commit under the same conditions), `unreadable` (a record exists but cannot be used) or `none` (no base asked for) |
| `base.commit` | string or null | the base commit (`diff`: the commit of the OLD record); null for `none` and for an executable |
| `base.path` | string or null | `diff`: the path of OLD; null when no input path was provided |
| `base.source` | string or null | `executable`, `record` or `unknown` when found; null otherwise |
| `base.grouping_rules` | number or null | grouping revision of the baseline, or null when unknown |
| `base.grouping` | string or null | `same`, `differ` or `unknown` when found; null otherwise |
| `base.reason` | string or null | why the record is `unreadable`; null otherwise |
| `base.conditions` | string or null | `same`, `differ` (see `conditions_differ`) or `unknown` (an executable records no conditions); null unless `found` |
| `base.conditions_differ` | array or null | the conditions that differ between the base and the target, out of `triple`, `rustc` and `build_conditions`; empty unless `conditions` is `differ`; null unless `found` |
| `base.text_bytes` | number or null | text section size of the base; null unless `found` |
| `base.text_delta` | number or null | `target.text_bytes` minus `base.text_bytes`; null unless `found` |
| `base.unattributed_delta` | number or null | change of the unattributed bytes; null when the group comparison is unavailable |
| `changes` | array or null | every listed group that changed, largest increase first; null when the group comparison is unavailable. Without `--scope` and `--filter`, the `delta`s plus `base.unattributed_delta` add up to `base.text_delta` |
| `changes[].key` | string | the function without type arguments |
| `changes[].crate` | string | current crate, or the baseline crate if the group was removed; used for `class` and filtering |
| `changes[].before_crate` | string or null | baseline crate in the selected view, or null for a new group |
| `changes[].after_crate` | string or null | current crate in the selected view, or null for a removed group |
| `changes[].class` | string | `own`, `std` or `other`, as in `breakdown` |
| `changes[].status` | string | `new` (no copy in the base), `removed` (no copy any more) or `changed` |
| `changes[].before_copies` | number | copies in the base |
| `changes[].after_copies` | number | copies now |
| `changes[].before_bytes` | number | bytes in the base |
| `changes[].after_bytes` | number | bytes now |
| `changes[].delta` | number | `after_bytes` minus `before_bytes` |
| `groups` | array | every group listed (all of them unless `--scope` or `--filter` narrow it), largest first, including those with one copy |
| `groups[].key` | string | the function without type arguments |
| `groups[].crate` | string | its crate |
| `groups[].class` | string | `own`, `std` or `other` |
| `groups[].copies` | number | copies |
| `groups[].bytes` | number | bytes of all copies |
| `filter` | object | what the lists were narrowed to; the totals (`target`, `breakdown`, `base`) always count everything |
| `filter.scope` | array | the classes listed, out of `own`, `std` and `other` |
| `filter.regex` | string or null | `--filter`, or null |
| `filter.shown` | number | groups listed in `groups` |
| `filter.total` | number | groups in the executable |

The version is a partial observation. A linked library can be the only
source of surviving metadata, and matching version strings can come from
different compiler builds. `target.rustc` is the explicit build condition
used by records and cache matching.

The source is `dwarf` for an embedded ELF or Mach-O DWARF producer,
or `elf-comment` for a NUL-terminated Rust string in ELF `.comment`.
Missing, truncated, conflicting, or unsupported metadata can leave
the field absent. The observation uses metadata in the executable
itself. External debug files and compressed DWARF are unsupported.
Indexed DWARF producer strings are skipped. ELF comments can still
provide a version.
In `diff`, the observation comes from the new executable only.
Reading a saved record does not infer a version.

## Windows

On Windows (`x86_64-pc-windows-msvc`) the executable is a PE file and its
function symbols are in the PDB that the linker writes beside it. mono-watch
reads the `.text` section from the executable and the function names and
lengths from the PDB. It tries the local PDB path recorded in the
executable, then the PDB beside it with the same stem (also with `-` written
as `_`, as Cargo names it). Unreadable or mismatched automatic candidates
do not stop the search. The PDB must match the executable's GUID and
linker age. An embedded network or device path is ignored.

A copy of a generic function lives inside the object file of your crate and
has no public symbol; the PDB names it only in its debug information. Build
the executable with line tables or more:

```sh
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release
```

Line tables do not change the generated code. Without them mono-watch stops
with exit status 1 and one line, `no procedure records for the executable's
own code in the PDB`, instead of a table that misses those copies. A missing
PDB is also exit status 1 (`cannot find the PDB ...`). When mono-watch
cannot tell which objects are your crate's (an unusual linker), it reads
every function the PDB names, and stops only if the PDB has no procedure
records at all. Sizes on Windows are the PDB procedure lengths, cut at the
next symbol. At an address with aliases, procedures take precedence and
otherwise equivalent entries use the smallest CodeView name. When
comparing with a record from 0.2.0 or earlier, regenerate that baseline
before interpreting changes to alias groups.

CodeView names closures and some implementations with ordinals such as
`closure$0` and `impl$3`. Inserting or reordering source items can renumber
them. A comparison can then show an old name removed and a new name
added even when the code it names did not change. Use the text section
totals to check overall size and inspect the source or PDB before
attributing the change to one closure or implementation.

In PowerShell, `show` needs nothing else:

```powershell
mono-watch show target\release\app.exe --own-crates app
```

and `track` takes its values from `rustc` and `git` the same way as the
[shell example above](#track-a-build):

```powershell
$env:CARGO_PROFILE_RELEASE_DEBUG = "line-tables-only"
cargo build --release
$triple = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
mono-watch track target\release\app.exe --name app `
  --triple $triple --rustc "$(rustc -V)" --build-conditions= `
  --commit (git rev-parse HEAD) --base (git merge-base HEAD origin/main) `
  --cache-dir "$env:LOCALAPPDATA\mono-watch" --own-crates app
```

`"$(rustc -V)"` passes the whole line, as in the shell example, so two
nightlies of one version do not share records. An empty value is written
`--build-conditions=`: Windows PowerShell 5.1 drops an empty `""` argument to
a program, and `--name=value` works in every shell.

## Cost

During development of mono-watch 0.2.1, one Linux x86_64 `track` run
with both a cache record and `--record-out` used 18.7 million user-space
instructions after the serialization change. See the [0.2.1 release
notes](release/v0-2-1.md#performance) for the comparison and test setup.

On different inputs, mono-watch 0.2.0 measured 122.4 million instructions
for an 8.2 MB ELF executable and 34.0 million for a 1.6 MB executable.
See the [0.2.0 release notes](release/v0-2-0.md#performance) for those
measurements and the [0.1.0 release notes](release/v0-1-0.md#measured)
for wall times and per-phase results.

When a debug build runs mono-watch (an `xtask`, say), set `opt-level = 3`
for it and the crates that read the executable; unoptimized, one run took
8.1 times the instructions of these settings (2,526.1 million against
313.3 million, same code and input)
([settings](release/v0-1-1.md#build-mono-watch-optimized-when-a-debug-build-runs-it)).
