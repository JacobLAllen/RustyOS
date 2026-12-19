# ADR 0001 — MIT License for Original RustyOS Code

- Status: Accepted
- Date: 2026-12-17
- Owner: lead systems engineer

## Context

The brief lets RustyOS choose an open-source license for its original code.
The reference project WacOS bundles Apple assets for personal use only, so no
code or assets may be copied from it. Third-party components (Linux kernel,
BusyBox, Limine, Inter fonts, Rust crates) keep their own licenses and must be
listed and respected.

## Decision

Use the MIT License (`LICENSE`) for all original RustyOS source code, scripts,
documentation, and original visual assets. Mark all workspace crates
`publish = false` because they are internal operating-system components, not
crates.io packages.

Bundle only third-party assets whose licenses allow redistribution with the
license text included (Inter fonts, SIL OFL 1.1). Fetch binary inputs (Linux
kernel, BusyBox, Limine, Alpine module source) at build time from pinned URLs
and verify their SHA-256 digests. List all third-party components and licenses
in `docs/licenses.md`. Keep `deny.toml` as the machine-checked policy for Rust
dependencies.

## Alternatives

- Apache-2.0: also permissive, but adds patent-termination and notice
  requirements that are not needed for M0.
- GPL-2.0-or-later for the whole OS: would match some bundled components but
  is more restrictive than intended for original Rust code.
- Dual MIT/Apache-2.0: common in Rust, but not needed for an OS image and adds
  bookkeeping.

## Consequences

- Original code can be reused and modified with attribution.
- Distribution of ISO images must include third-party notices and respect
  GPL-2.0 source-availability obligations for the kernel, modules, and
  BusyBox. `docs/licenses.md` records the exact pinned versions and sources.
- The license can be changed by the project owner later, but M0 uses MIT.
