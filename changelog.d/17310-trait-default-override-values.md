<!-- section: Fixed -->
- A changed Rust trait default no longer gets `direct_owner_call` credit
  from a call whose receiver is the overriding type through an enum variant
  (`E::A.area()`), a `const` or `static` (including one declared
  `&dyn Shape`), a `use Square as Circle` or `type` alias, a lowercase
  variant or tuple-struct pattern, a factory declared to return an alias, a
  `Deref` holder, a trait-level generic or `Self::` projection return, or an
  unboxed move or block tail (`let t = s;`, `{ ..; s }`). A receiver named
  with non-ASCII characters, which ripr cannot type, fails closed. The same
  spellings over a type that keeps the default keep their credit (#17310).
