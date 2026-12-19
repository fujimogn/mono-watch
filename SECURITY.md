# Security

## Supported versions

Only the latest release receives security fixes. Fixes are published as the
next patch release after the latest release; older versions do not receive
fixes or backports. Upgrade to the latest patch release to receive security
fixes.

## What mono-watch touches

mono-watch only reads. It reads the executable given with `--binary`, the
base record in `--cache-dir`, and, on Windows, the PDB the executable names or
the one beside it. It never runs the executable, opens no network
connection, and starts no other process. The only
files it writes are its records: one JSON file per commit in `--cache-dir`,
and the file given with `--json-out`. A record holds function names, sizes,
and the build key (`--name`, `--triple`, `--rustc`, `--build-conditions`,
commits), not file contents.

## Reporting a vulnerability

Use GitHub private vulnerability reporting. Open the
[repository's Security Advisories page](https://github.com/fujimogn/mono-watch/security/advisories)
and select **Report a vulnerability**.

Include the affected version, what is affected, and the potential impact.
Before sharing an executable, a record, or command output, remove
credentials, personal data, and private parts of local paths. Keep the
details in the private report while the maintainer investigates.
