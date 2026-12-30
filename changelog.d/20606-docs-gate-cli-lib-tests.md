<!-- section: Internal / CI -->
- The `routed-rust.yml` docs gate compiles only the `cli` lib test area for a `docs/CI.md` change, not the whole `ripr` lib test target, which can need more memory than its 16 GB runner has. It now also requires the exact passing result of the second `docs/CI.md` contract in that module, which it skipped before (#20606).
