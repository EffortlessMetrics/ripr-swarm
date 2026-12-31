<!-- section: Fixed -->
- `ripr pr-evidence` now rejects an invalid `ripr.toml` and applies the
  `[languages]` selection and file patterns used by `ripr check`. It flags
  changes outside the analyzed scope and offers Cargo mutation commands
  only for Rust findings (#21942).
