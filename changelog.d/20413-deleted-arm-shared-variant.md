<!-- section: Fixed -->
- Rust: a deleted match arm no longer reads `exposed` from an assertion that
  names the variant the arm returned when another arm or return site of the
  same function still yields that variant. The test's input runs the other
  site, so it passes with or without the arm; the finding now reads
  `weakly_exposed`. A removed arm whose variant no other site returns keeps
  its reading (#20413).
