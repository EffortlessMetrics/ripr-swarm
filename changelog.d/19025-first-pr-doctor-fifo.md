<!-- section: Fixed -->
- `ripr first-pr` and `ripr doctor` no longer hang when the checkout has a
  FIFO at `xtask/src/command.rs`, `target/ripr/reports/repo-exposure-latency.json`
  or `target/ripr/reports/start-here.json`. These fixed paths are now read
  only when they are regular files (#19025).
