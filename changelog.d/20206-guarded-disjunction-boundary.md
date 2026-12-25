<!-- section: Fixed -->
- Rust: a boundary test that passes literal arguments no longer reads
  `exposed` when another operand of the changed `||` condition already
  decides it (`if flag || price >= 100` tested only with `cut(100, true)`)
  (#20206).
