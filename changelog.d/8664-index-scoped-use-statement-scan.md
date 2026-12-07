<!-- section: Changed -->
- The Rust repo-seam arm readings reuse one scan per test file for the
  foreign-import and macro-defined-name check, instead of re-parsing the
  test file for every seam that asks (#8664).
