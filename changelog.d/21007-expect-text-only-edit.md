<!-- section: Fixed -->
- Rust: an edit that changes only the text of `.expect("..")` no longer reads
  `exposed` from an assertion on the returned value, which passes with any
  text. ripr now says that only a panic's text changed and that no related test
  reads it. A `#[should_panic(expected = "..")]` test that tells the two texts
  apart keeps the finding `exposed` (#21007).
