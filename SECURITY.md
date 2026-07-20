# Security Policy

## Reporting a Vulnerability

Please report suspected vulnerabilities privately to the maintainers (open a
GitHub Security Advisory on this repository). Do not file public issues for
unpatched vulnerabilities.

## Dependency Vulnerability Scanning

Every CI run executes `cargo audit` (via `rustsec/audit-check`) against
`Cargo.lock`. The audit job is never disabled wholesale; individual advisories
may only be ignored via `.cargo/audit.toml`, and every ignored advisory must
have a risk-acceptance record in this file.

## Risk Acceptance Register

### RUSTSEC-2023-0071 — `rsa` Marvin Attack (ACCEPTED, runtime-unreachable)

- **Advisory**: RUSTSEC-2023-0071 — Marvin Attack: potential key recovery
  through timing sidechannels in RSA decryption (`rsa` 0.9.10 in `Cargo.lock`).
- **Dependency source**: `rsa` enters `Cargo.lock` exclusively through the
  chain `sqlx -> sqlx-mysql -> rsa` (and `sqlx-macros-core -> sqlx-mysql`),
  i.e. only via sqlx's **optional `mysql` feature**.
- **Why accepted**: this workspace is PostgreSQL-only. The workspace enables
  `sqlx` with `default-features = false` and features
  `runtime-tokio-rustls, postgres, macros, uuid, chrono, migrate` — the
  `mysql` feature is never activated by any crate or feature combination,
  so `sqlx-mysql` and `rsa` are never compiled.
- **Runtime-unreachable evidence** (reproducible commands):
  - `cargo tree --workspace --all-features -i rsa` → `warning: nothing to
    print.` — `rsa` is absent from the feature-resolved build graph.
  - `Cargo.lock` inspection: the only package listing `rsa` as a dependency
    is `sqlx-mysql`; the only packages listing `sqlx-mysql` are `sqlx` and
    `sqlx-macros-core`, both behind the disabled `mysql` feature.
  - `grep -rn mysql Cargo.toml crates/*/Cargo.toml` → no `mysql` feature is
    requested anywhere in the workspace.
  - The shipped artifact is built by `cargo build --release -p k3s-platform`
    from the same workspace; what is not in the build graph cannot be linked
    into the binary or the container image.
- **Accepted on**: 2026-07-17 (M0 release candidate).
- **Review date**: 2027-01-17 (re-verify at every milestone and at least
  every 6 months).
- **Conditions to remove this ignore** (any one suffices):
  1. `rsa` publishes a fixed release and the upgrade reaches our lockfile —
     then simply drop the ignore entry.
  2. Any crate in this workspace enables sqlx's `mysql` feature (or any other
     path that pulls `rsa` into the resolved build graph) — the acceptance
     rationale becomes void; the ignore MUST be removed and the advisory
     re-evaluated before merge. CI must then fail until `rsa` is patched.
  3. sqlx removes or patches its `rsa` dependency.
