<!-- section: Fixed -->
- A Rust associated type (`type Buffer;` in a trait, `type Buffer = ..;` in an
  impl, also when a `macro_rules!` body spells the impl) no longer makes a
  same-named struct look ambiguous. A bare `Buffer` path never names an
  associated type, so `let mut buffer = krate::Buffer::new(); buffer.format(0)`
  is a direct call of `Buffer::format` again instead of a weak name match. A
  second struct, enum, union or type alias of the name, anywhere in the
  workspace, still withholds the receiver type (#17827).
