<!-- section: Fixed -->
- The Rust fallback scanner retains expect-test snapshots around wrapped comparisons,
  quotes in raw strings, and same-line error observers. An assertion following
  the raw-string snapshot keeps its own source line and grade (#16480).
