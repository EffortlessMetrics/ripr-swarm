<!-- section: Fixed -->
- Tests keep credit for their assertions when the doubt sits in another crate
  of the workspace: a `#[macro_use] extern crate` inside a wrapper macro or a
  source file two modules `include!` no longer stops credit in every other
  crate (#21515).
