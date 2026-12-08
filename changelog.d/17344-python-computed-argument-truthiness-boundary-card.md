<!-- section: Fixed -->
- Python: a `len()` boundary change (`return len(label) <= 63` to `<= 64`)
  that a related test already asserts with `assertTrue`/`assertFalse`/bare
  `assert` on a repeated-string argument (`"a" * 64`), or on an argument
  static evidence cannot evaluate (`make_label(64)`), no longer gets a ready
  repair card, pilot "Python repair is ready" or `ripr agent repair` start.
  A docstring `:param pos:` line no longer hides such a split boundary input.
  The finding stays `weakly_exposed` with the limitation disclosed; the
  assertion stays uncredited (#17344).
