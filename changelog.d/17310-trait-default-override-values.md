<!-- section: Fixed -->
- A changed Rust trait default no longer gets `direct_owner_call` credit
  from a call whose receiver is the overriding type through an enum variant
  (`E::A.area()`, or `A` after `use E::*`), a `const` or `static` (bare,
  path-qualified or associated, including one declared `&dyn Shape`) that is
  the only declaration of its name, a `use Square as Circle` or `type` alias
  in the test's scope, a lowercase variant or tuple-struct pattern, a
  factory declared to return an alias, a `Deref` holder, a trait-level
  generic or `Self::` projection return, or an unboxed move, reborrow
  (`&*s`), labelled or plain block tail. A move chain longer than eight hops
  and a receiver named with non-ASCII characters fail closed. The same
  spellings over a type that keeps the default keep their credit (#17310).
