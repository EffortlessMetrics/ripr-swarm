<!-- section: Internal / CI -->
- The test for a Rust file with thousands of tests judges how much text a check
  reads instead of how long it takes, so a busy test runner no longer decides
  it. The time limit of the Python long-line case now only ends a hang; a unit
  test holds its growth. The opt-in `ripr_work_counts` trace line has a new
  `rust_text_bytes_read` count (#21393).
