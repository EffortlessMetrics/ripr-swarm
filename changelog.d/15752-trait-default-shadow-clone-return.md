<!-- section: Fixed -->
- A changed Rust trait default no longer gets direct owner credit (on main,
  one shape read `exposed`) from a call that runs an override through a block
  tail naming an inner `let` that shadows an outer binding, a chained
  `.clone().clone()`, a tuple field (`p.0.area()`), a method-call receiver
  (`h.get().area()`), or a local bound by a workspace function or method,
  `clone` included, declared to return the overriding type. The same
  receivers of a type that keeps the default keep their credit (#15752).
