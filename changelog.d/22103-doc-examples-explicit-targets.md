<!-- section: Fixed -->
- `ripr check` reads a Rust library's doc examples as tests when its
  `Cargo.toml` gives a test, bench, example or binary target a `path`, or sets
  `autolib = false` beside a `[lib]` table. It used to ignore all of them,
  so code checked only by its doc example read as if no test ran it (#22103).
