<!-- section: Fixed -->
- `ripr check` starts fewer Git processes on a Rust change that touches many
  files. It asked Git about the same cache folder again for each changed file
  when it looked up `ripr agent stub` commands; it now asks once. A new test
  fails if Git processes or repeated file reads grow with the repository, or
  Git processes with the number of changed files (#21212).
