# Moving to mono-watch 0.3.1

Existing CLI commands, saved records, and cache paths work as before. The
default text and JSON reports are byte-for-byte unchanged from 0.3.0.
If you are upgrading from an earlier version, see the
[0.3 migration guide](migrate-to-0-3.md) for the cache and JSON changes.

To group the report's crate attribution by the trait's defining crate, pass
`--crate-attribution trait` to `show`, `diff`, or `track`. Each run emits one
view. An explicit selection adds a `crate_attribution` string to the
[schema 2 report](https://github.com/fujimogn/mono-watch/blob/HEAD/docs/reference.md#report-json-keys).
With an explicit `type`, the existing fields keep their default values.
With `trait`, the crate values and breakdown can reflect the trait view.
Scripts that reject unknown fields can omit the option to keep their
existing JSON contract.

For library users, the Cargo dependency requirement `"0.3"` still applies.
Existing callers can keep using the same API. Set `RenderOptions::crate_attribution`
to select a view. The minimum supported Rust version is still 1.89.
