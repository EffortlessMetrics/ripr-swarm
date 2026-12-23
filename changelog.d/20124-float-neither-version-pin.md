<!-- section: Fixed -->
- Rust: a changed float literal that a function returns as its whole tail,
  or from an arm of the match that is its whole body, no longer reads
  `exposed` because a test pins the function's result to a float that
  neither version returns (`100.0` changed to `100.5`, pinned `7.25`). Such
  a test fails before and after the change. A pin of the new value, in any
  spelling, keeps its credit (#20124).
