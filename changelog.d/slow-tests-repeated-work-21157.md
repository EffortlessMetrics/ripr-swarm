<!-- section: Internal / CI -->
- Some of the slowest tests in a merge-queue run no longer repeat identical
  work or wait in sequence: the readiness saved-workspace lifecycle test, the
  termination-qualification hanging-stub test, the three context JSON schema
  tests, the help-proof timeout cleanup test, the flake-ledger guard check,
  the fixture denominator floor check, the reserved stop-reason scan and the
  two `check --json` Git-timeout identity tests. No assertion is removed
  (#21157).
