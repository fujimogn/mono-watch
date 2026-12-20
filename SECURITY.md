# Security

## Supported versions

The latest release receives security fixes in patch releases. Upgrade to
the latest release to receive fixes.

## What mono-watch touches

`show`, `diff`, and `track` read the executables or records you pass to
them. `track` can also read a base record from `--cache-dir`. On Windows,
mono-watch uses an explicit PDB path if you supply one. Otherwise it looks
for a local PDB named by or beside the executable. It ignores embedded
network and device paths.

mono-watch does not run your executable or start other processes. `show`
and `diff` do not write files. `track` can write one JSON record per commit
in `--cache-dir` and a copy to `--record-out`. It writes temporary files
before replacing records. A record contains function names, sizes, commit
identifiers and build conditions, without storing the executable itself.

## Reporting a vulnerability

Open the [Security Advisories page](https://github.com/fujimogn/mono-watch/security/advisories)
and select **Report a vulnerability**.

Include the affected version and the impact. Before sharing an executable,
a record, or command output, remove credentials, personal data, and private
parts of local paths. Keep the details in the private report while the
maintainer investigates.
