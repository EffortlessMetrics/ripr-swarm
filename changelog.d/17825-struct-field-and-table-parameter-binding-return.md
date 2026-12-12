<!-- section: Fixed -->
- A Rust test that pins an owner's whole struct return now earns `exposed`
  when a changed `let` binding is returned as one field of a struct literal
  and the pin differs between the old and new value. The struct must be a
  same-file `#[derive(PartialEq)]` struct of integer, `bool` and `&str`
  fields, and the test must sit in the owner's file. A byte table passed as a
  `&[u8; N]` parameter is read too, as in the `hex` crate's `byte2hex`. A
  test that reaches the owner only through another function no longer hides
  a direct pin. An input at which both versions agree stays `weakly_exposed`,
  and shapes the evaluator cannot read keep their earlier reading (#17825).
