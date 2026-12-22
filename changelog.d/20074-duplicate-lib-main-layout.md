<!-- section: Fixed -->
- A bare match-arm input in a test file named by the same inline module
  layout under both the `lib.rs` and `main.rs` roots no longer reads
  `exposed` when the two roots' parent modules bind the name differently:
  ambiguous duplicate layouts do not credit the input as the scrutinee's
  variant, while duplicate layouts whose immediate parent scopes agree
  keep that parent's reading (#20074).
