<!-- section: Fixed -->
- A Rust field-collection comparison (`assert_eq!(c.items, d.items)`) no
  longer keeps `exposed` when one side ran the owner and the other side is
  built through a helper function, a builder or other method call, an alias or
  reassignment, an operator overload or `collect`/`into` running a crate trait
  impl, a crate macro, a pattern `let` or a `&mut` borrow into a call that ripr cannot
  show is independent of the owner: both sides may move together, so the
  changed push cannot be observed. Struct literals, `vec![..]`, constructors
  and same-crate fixture helpers that never reach the owner stay independent
  (#18003, #7135).
