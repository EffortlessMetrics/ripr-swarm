<!-- section: Internal / CI -->
- `cargo xtask verify-test-shards` rejects Nextest `flakyError` and `rerunError`
  elements even when the selected JUnit report has zero error counts (#12703).
