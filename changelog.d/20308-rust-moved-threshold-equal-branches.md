<!-- section: Fixed -->
- Rust: a moved guard threshold (`if n >= 10 { return 10; } n` to
  `n >= 12`) no longer reads `exposed` from a test at an input where the
  guard's return equals the rest of the function (`cap(10)`). Only an input
  where the two versions return different values counts (#20308). When no input does (`n >= 10` to
  `n >= 11` with the same guard), the edit credits no test, and the finding
  says so.
