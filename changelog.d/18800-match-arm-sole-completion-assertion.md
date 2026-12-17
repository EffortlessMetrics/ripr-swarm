<!-- section: Fixed -->
- A Rust `return_value` finding now reads `exposed` when the only assertion on
  the owner's result sits in a `match` arm that the test must take to finish,
  because every other arm is `panic!`, `todo!`, `unimplemented!` or
  `unreachable!`. An arm the test can skip (`None => {}`), a guarded arm, and
  an arm head that binds a name (`Some(amount) =>`) stay `reachable_unrevealed`
  (#18800).
