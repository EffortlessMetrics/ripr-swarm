<!-- section: Changed -->
- `ripr check` on many changed Rust files is faster: the old text of the changed files is read on every core instead of one file after another. No finding changes (#11613).
