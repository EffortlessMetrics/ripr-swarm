<!-- section: Fixed -->
- A Rust test that pins an owner's whole tuple return now earns `exposed`
  when a changed `let` binding is returned as one tuple element and the pin
  differs between the old and new value, for example a nibble encoder built
  from hex masks, shifts and a byte table. An input at which both versions
  agree stays `weakly_exposed`, and shapes the evaluator cannot read keep
  their earlier reading (#17430).
