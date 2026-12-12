<!-- section: Fixed -->
- A Rust test that calls a generic entry with a typed argument
  (`buffer.format(0u128)` for `fn format<I: Integer>(&mut self, i: I)` whose
  body calls `i.write(..)`) now reaches the impl of that trait method for the
  argument's type, the `Trait::method(self, ..)` impl it dispatches to, and
  the private free helpers those impls call, including impls spelled by a
  `macro_rules!` with plain identifier arguments. These owners read
  `propagation_unknown` with the test related as `helper_owner_call` instead
  of `no_static_path`; propagation abstains because the dispatch hops are not
  shown to forward the owner's result. A `u64` argument does not reach the
  `u128` impl, an untyped literal reaches nothing, and a method name that
  another workspace trait also declares is not followed (#16041).
