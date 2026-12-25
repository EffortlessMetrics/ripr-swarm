<!-- section: Internal / CI -->
- The `Rust-only feature lane` job runs its tests with `cargo nextest run` and
  its doctests in a separate step, with a 60-minute limit. One test binary at a
  time, it was cancelled by its 45-minute limit before the doctests finished
  (#20634).
