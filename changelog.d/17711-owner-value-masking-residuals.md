<!-- section: Fixed -->
- A Rust test that discards a `bool` owner's result now reads masked when the
  owner's `if` chain compares against a same-file `const` or `static` of a
  primitive type, and a test helper call is read through the file's ignoring
  helper when the test binds the same name only in a closure, `match` arm,
  `if let` or `for` whose scope does not hold the call (#17711).
