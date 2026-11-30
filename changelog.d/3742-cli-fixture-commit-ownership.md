<!-- section: Internal / CI -->
- CLI fixture setup and head-advance commits use the existing isolated Git
  helper, including its maintenance, deadline and commit-reconciliation rules.
  Full no-write snapshots retain every file and report the failing path when
  a read fails; fixture copies retain source and destination context (#3742).
