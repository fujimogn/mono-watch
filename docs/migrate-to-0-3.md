# Moving to mono-watch 0.3

## If you read JSON

Report JSON and record JSON are separate formats. Update report readers for
schema 2. Use `base.source` to distinguish a record from an executable.
For an explicit `diff` input, `base.path` now includes the path of the
baseline record even when it has a commit. Use `before_crate` and
`after_crate` for the two sides of a group change. Attribution alone can
produce a change with a zero byte delta.

When the CLI cannot establish that grouping rules match, the report still
gives `base.text_delta` and sets `changes` to null. An empty changes array
means the comparable groups did not change. The CLI also writes schema 2
**records**, including at `--record-out`. Use 0.3 or later to read these
records with `diff`. The 0.2 CLI only reads schema 1.

## If you share a cache with mono-watch 0.2

You can keep the same cache directory. Version 0.3 writes to a new layout
and reads older records when their complete identity matches. Version 0.2
only sees its own layout, so a baseline written only by 0.3 appears as
`base: missing` in 0.2. Keep a record made with 0.2 for any comparison you
still need to run on 0.2. Re-recording the same commit with 0.2 after 0.3
has saved it leaves the 0.3 record in use by 0.3.

Older records have unknown grouping rules. To compare groups, use the same
mono-watch version to run `track` on both original executables. Pass the
same target, full `rustc -V` line and build flags, and keep each executable's
original commit label. Fresh records use the new layout alongside the old
files. If only the old record remains, you can still compare section sizes.

## If you call the Rust API

Existing calls to `Cache::load`, `Cache::store`, `compare`, and
`Base::Found` still compile. Use the path returned by `Cache::store` for
new records. `Cache::path` continues to describe the legacy location.
A record with different conditions or a different commit in the requested
cache slot counts as missing. Malformed records are still unreadable.

An analysis produced by mono-watch carries its grouping revision.
`Record::new` keeps the revision from its analysis, so an analysis read
from a schema 1 record stays unversioned. `compare` can now return
attribution-only changes. It compares the supplied analyses, as before.
Use `MeasuredBase::new` to check their recorded grouping rules when making
a report. `Base::Found` continues to accept a caller-supplied comparison
and renders it as given.
