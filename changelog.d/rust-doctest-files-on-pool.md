<!-- section: Changed -->
- `ripr check` on a Rust workspace with many documented functions spends
  less time building its index: the doc examples of different files are now
  read on the worker threads instead of one after another. A repeat check
  of ten commits of bevy went from 9.5 s to 8.9 s on four cores. No finding
  changes (#19064).
