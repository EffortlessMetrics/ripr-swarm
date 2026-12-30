<!-- section: Fixed -->
- Rust: a loop over constant array rows that all give the same result on
  both versions no longer reads `exposed` when the argument takes one more
  step: the call sits in a `for _ in [..]` loop, is arithmetic on the row
  value (`cut(x % 2)`), or names a local bound to a literal or to the row
  (`let x = 1;`, `let p = (x, 9);` read as `p.0`) (#20229).
