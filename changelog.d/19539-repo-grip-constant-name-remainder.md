<!-- section: Fixed -->
- Repo exposure no longer grades a Rust `return_value` seam `strongly_gripped`
  from a proximity-only test whose assertion is written `std::assert_eq!(..)`
  (or `assert_eq![..]`) with a message naming the owner's type, or when an
  inherent method merely shares its name with another type's trait method
  (`Size::from` beside `impl From<u64> for Other`); the compared operands are
  read, not the message, and the implicit-dispatch exemption follows the
  selected owner (#19539).
