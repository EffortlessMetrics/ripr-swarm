<!-- section: Fixed -->
- Tuple one-field struct owners no longer read `exposed` when a test shares the
  constructor name on agreeing literal operands (operator syntax, `matches!`,
  bound results, and one-step literal bindings) while separating inputs still
  credit the changed tail. A function written on one line reads the same way
  (#19602, #19599).
