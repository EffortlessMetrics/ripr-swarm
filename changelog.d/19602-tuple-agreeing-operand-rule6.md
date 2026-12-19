<!-- section: Fixed -->
- Tuple one-field struct owners no longer read `exposed` when a test shares the
  constructor name on agreeing literal operands (operator syntax, `matches!`,
  bound results, and one-step literal bindings) while separating inputs still
  credit the changed tail (#19602).