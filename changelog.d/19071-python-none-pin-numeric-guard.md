<!-- section: Fixed -->
- Python's exact `is None` pin now reads numeric ordering guards
  (`amount >= 5` to `amount > 5`) and a `return amount` arm for a literal call.
  An on-boundary pin reads `exposed`, and an off-boundary pin keeps its
  `weakly_exposed` reading with the `amount == 5` discriminator instead of
  falling to `static_unknown` (#19071).
