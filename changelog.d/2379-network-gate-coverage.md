<!-- section: Internal / CI -->
- `cargo xtask check-network-policy` covers the extended source set
  (`.mts`, `.cts`, `.cjs`, `.mjs`, `.bash`, `.psm1`, `.bat`, `.cmd`),
  case-insensitive needles, whitespace-stripped matching, and a two-tier
  untracked-file set (tracked-only stale/orphan detection, union for live
  violations) (#2379).
