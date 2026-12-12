<!-- section: Fixed -->
- For Python edits that change only whether a comparison includes equality
  (`>` to `>=`, `<` to `<=` or the reverse), RIPR uses the input value when
  every test call skips the guard that could reassign it. A test away from
  the boundary now reads `weakly_exposed` (#18203).
