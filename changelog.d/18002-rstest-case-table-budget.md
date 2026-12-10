<!-- section: Fixed -->
- Rust: activation now bounds the inputs an rstest test feeds one call when
  its `#[case]` rows cross a constant-row `for` table, at 4096 rows. A larger
  product leaves that call's inputs unresolved (a boundary then reads
  `infection_unknown` unless another call settles it) instead
  of growing without limit. Two runtime-labeled verdict-corpus cases now lock
  in the case-by-table credit and the correlated-columns control (#18002).
