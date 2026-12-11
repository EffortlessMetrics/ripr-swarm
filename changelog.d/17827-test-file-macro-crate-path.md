<!-- section: Fixed -->
- A Rust integration test file that generates its tests with its own
  `macro_rules!` (as itoa does with `test! { name(value, expected) .. }`) no
  longer loses the crate-qualified receiver type of every test in the file.
  `let mut buffer = krate::Buffer::new(); buffer.format(..)` is a direct call
  of `Buffer::format` for the plain and the generated tests when each macro of
  the file is defined in it before use and neither a definition nor an
  item-position call can emit a `mod`, `use`, `extern crate` or type item. A
  macro that can, a macro defined elsewhere, or a call that spells the crate
  name still withholds the receiver type (#17827).
