<!-- section: Fixed -->
- Rust: a test that calls a method on a value another method returned
  (`let arg = raw.first(); arg.is_stdio()`, `raw.maybe().unwrap().is_stdio()`)
  now counts as calling that method. Before, the test read as never calling it.
  ripr does not read the returned value, so the check is not credited as
  `exposed`. (#20824)
