<!-- section: Fixed -->

- Python: a changed numeric literal, strip side, `round` digit count, sort
  direction or `get` fallback is no longer downgraded to `weakly_exposed`
  when the edited function calls a function of its own module that calls it
  back, since that call can reach the changed line with an input no test
  spells (#19538). A same-named method on another object
  (`text.count(sep)`) does not count as such a call.
