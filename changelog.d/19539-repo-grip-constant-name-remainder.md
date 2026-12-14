<!-- section: Fixed -->
- Repo exposure no longer grades a Rust `return_value` seam `strongly_gripped`
  from a proximity-only test whose assertion is written `std::assert_eq!(..)`
  (or `assert_eq![..]`) with a message naming the owner's type, or whose
  message or format arguments name the shared constant while its operands tie
  to nothing (`assert_eq!(units.len(), 2, "MIB units")`); the compared operands
  are read for non-constant names and the whole statement for constants.
  A free function or inherent method is never treated as dispatched by a trait
  call, including an inherent `Size::from` beside `impl From<u32> for Size`,
  while a trait method on the name path keeps the stand-down; a trait method
  that only shares the owner's name does not (#19539).
