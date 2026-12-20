# Moving to mono-watch 0.3

Keep your existing cache directory. mono-watch can read older records whose
name, target, compiler, build conditions, and commit match the request. Their
grouping rules are unknown, so a comparison can report the text section change
without claiming changes to individual groups. To compare groups, use the
same mono-watch version to run `track` on both original executables. Pass the
same target, full `rustc -V` line, and build flags, and keep each executable's
original commit label. This writes fresh records alongside your existing ones.

Scripts that read JSON reports should check `schema`. In schema 2, read
`base.source` to distinguish a record from an executable, and use
`before_crate` and `after_crate` to read attribution for either side of a
group change. A missing side has a null crate. With unknown or different
grouping rules, `base.text_delta` is available and `changes` is null.

Existing Rust calls to `Cache::load`, `Cache::store`, `compare`, and
`Base::Found` still compile. Use the path returned by `Cache::store` when you
need the path of a newly saved record. `Cache::path` still describes the older
layout.
