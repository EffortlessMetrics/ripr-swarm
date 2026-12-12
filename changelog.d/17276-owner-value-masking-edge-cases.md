<!-- section: Fixed -->
- A Rust test that passes the changed function's result through a helper
  keeps its `exposed` reading when the helper it calls may not be the
  file's argument-ignoring helper: the test rebinds that name locally (a
  deferred `let`, a closure or `match` parameter), or a glob import may
  bring in another function of that name. A test of a `bool` function whose
  body is an `if` chain keeps its strong grip when a comparison, `!` or `%`
  in the chain may run a user-defined operator that can panic. A raw-spelled
  call such as `r#ignore(..)` is read as a call of `ignore` (#17276, #17184).
