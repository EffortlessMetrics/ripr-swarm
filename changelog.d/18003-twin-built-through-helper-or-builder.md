<!-- section: Fixed -->
- A Rust field-collection comparison (`assert_eq!(c.items, d.items)`) no
  longer keeps `exposed` when one side ran the owner and the other side is
  built through a helper function, a builder or other method call, or any call
  ripr cannot show is independent of the owner: both sides may move together,
  so the changed push cannot be observed. Struct literals, `vec![..]` and
  `new`/`default`/`from`/`with_capacity` constructors stay independent
  (#18003, #7135).
