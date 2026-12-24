<!-- section: Fixed -->
- Rust: a boundary test no longer reads `exposed` when another operand of
  the changed `||` condition already decides it
  (`if flag || price >= 100` tested with `flag = true`) (#20206).
