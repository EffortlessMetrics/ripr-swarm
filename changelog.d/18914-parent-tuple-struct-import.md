<!-- section: Fixed -->
- A Rust test module that imports its tuple struct by name
  (`use super::Wrap;`, as unicase's in-file tests do) no longer loses the
  direct relation to `Wrap(4).method()`: it now reads the same as the
  `use super::*;` spelling. Only `super::Name` from a test module at the file
  root, where that root declares the tuple struct and the changed method's
  `impl`, counts; a renamed import, another module's same-named function and a
  same-named struct in a different file still leave the receiver untyped
  (#18914).
