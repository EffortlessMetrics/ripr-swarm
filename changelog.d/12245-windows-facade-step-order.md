<!-- section: Internal / CI -->

- The nightly Windows advisory lane runs the retained file-policy facade step immediately after unit run 2, so its `cargo test -p xtask` reuses the `-p xtask` build that run's own facade observation leaves behind instead of recompiling `ripr` and `xtask` (7m35s of a 20-minute deadline on run 49071240050) (#12245, #5044).
- The isolated policy facade forwards its child's phase and Cargo-child lines while the child runs, so an outer deadline now names the check that was in flight instead of only the cadence line (#5044).
