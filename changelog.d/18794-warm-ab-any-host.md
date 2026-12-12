<!-- section: Internal / CI -->
- `cargo xtask warm-ab` now runs on any host instead of refusing a non-Unix
  host, and the measured copy of each binary keeps the executable's own file
  extension so it can still start there (#18794).
