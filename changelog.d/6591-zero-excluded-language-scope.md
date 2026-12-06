<!-- section: Fixed -->
- `ripr zero status` no longer reports RIPR Zero `achieved` when the diff
  changed source in a language ripr does not analyze, such as Go. The report
  is `incomplete` with a warning naming the excluded language, and Rust debt
  in a mixed diff still reads `not_yet` (#6591).
