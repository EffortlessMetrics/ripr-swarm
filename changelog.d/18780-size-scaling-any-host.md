<!-- section: Internal / CI -->
- `cargo xtask size-scaling` now runs on any host instead of refusing a
  non-Unix host, and the measured copy of the binary keeps the executable's own
  file extension so it can still start (#18780).
