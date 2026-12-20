# Release checklist

Run the README examples against the current crate, then check both figure
themes and the links in the package README.

- Read the README as a new user. Follow the setup and the first example.
- Check for old measurements, figures, and version history. Keep history in the changelog.
- Check both the author and committer of each release commit.

Run `cargo test --locked --all-targets` and `cargo publish --dry-run --locked`.

Push `main`, wait for green CI, verify the figures and links on GitHub, then run `cargo publish`.

For a changed figure, export `docs/assets/flow.architecture.json` as SVG in
Archify and run `bun docs/assets/export-flow.ts <export.svg>` for both themes.
