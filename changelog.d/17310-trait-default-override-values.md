<!-- section: Fixed -->
- A changed Rust trait default no longer gets `direct_owner_call` credit
  from a call whose receiver is the overriding type through an enum variant
  (`E::A.area()`, or `A` after `use E::*`), a `const` or `static` (bare,
  path-qualified or associated) that is the only declaration of its name, a
  `use Square as Circle` rename or a `type` alias used as a type in the
  test's scope, a lowercase variant or tuple-struct pattern, a factory
  declared to return an alias, a `Deref` holder, a trait-level generic or
  `Self::` projection return, or an unboxed move, reborrow (`&*s`),
  labelled or plain block tail. Default-type receivers spelled the same way
  keep their credit, with two fail-closed exceptions: a receiver named with
  non-ASCII characters, and a `const` or `static` declared `&dyn Shape`,
  lose credit whatever value they hold. A value traced back through more
  than eight `let` bindings also fails closed (#17310).
