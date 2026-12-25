<!-- section: Fixed -->
- TypeScript/JavaScript: the reading for a `return <expression>` replaced by a
  literal every related test already expects now also applies when the replaced
  expression calls another function of the package that only computes a value,
  and when the same test checks other functions too. A changed clause of a
  returned condition (`a && b` to `a || b`, `n > 0` to `n >= 0`) is read the
  same way when every related check expects the result the edit cannot change.
  Both read `weakly_exposed` instead of `exposed` (#18936).
