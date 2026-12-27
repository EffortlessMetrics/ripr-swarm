<!-- section: Internal / CI -->
- The CI test harness can now exercise one Cargo workspace with two isolated
  Nextest readers. It checks the prepared products before listing or running
  tests and retains the status of each reader (#8194).
