<!-- section: Fixed -->
- Rust: a test that compares a whole struct with `assert_eq!` now counts for a changed condition when the test holds more than one assertion. Before, RIPR said that no assertion observed the change. (#21376)
