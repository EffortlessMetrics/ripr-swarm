<!-- section: Fixed -->
- Rust: a changed comparison against a named constant (`x >= LIMIT`) no
  longer takes the value of a `LIMIT` that the file declares in a different
  module. When the changed function imported another `LIMIT` (`use
  limits::LIMIT;`, a multi-line `use`, or a glob), ripr read the wrong value
  and reported a test at that value as `exposed` although it passed before
  and after the change. A constant is now read only when it is declared in
  the changed function's own module or body, or imported by name from a
  module beside it in the same file; otherwise the boundary stays
  unresolved (#20577).
