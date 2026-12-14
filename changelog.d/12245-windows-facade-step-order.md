<!-- section: Internal / CI -->

- The nightly Windows advisory lane gains a `cargo test -p xtask --no-run` warm-up step before its retained file-policy facade step, matching the facade command's package selection (a test-name filter does not change what Cargo compiles) so a cold `-p xtask` build is paid outside the facade's 20-minute wrapper instead of inside the checks' budget; the pair sits directly after unit run 2, which usually leaves that selection warm and makes the warm-up seconds. The facade command, its checks, admission, and wrapper are unchanged (#12245).
- The isolated policy facade forwards its child's phase and Cargo-child lines while the child runs, so an outer deadline names the check that was in flight instead of only the cadence line (#5044).
