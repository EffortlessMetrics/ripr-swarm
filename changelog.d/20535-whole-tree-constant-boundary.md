<!-- section: Fixed -->
- A guard that compares a parameter with a same-file integer constant
  (`if subtotal >= DISCOUNT_THRESHOLD`) on an added line, which is every line
  of a whole-repository check (`ripr check --candidate-tree`), no longer
  reads `infection_unknown` with "ripr cannot see its value statically" when
  every related test calls only the owner, directly and with integer
  literals, and uses no macro but the plain assertions, one of those inputs
  enters the guard and none is the constant's value. It reads `weakly_exposed`, so `ripr baseline create
  --from-check` records the gap instead of `Entries: 0`. The new reading
  does not apply when the constant has no single readable value (declared in
  another file or more than once) or when a related test also calls a
  helper or a wrapper macro, or passes a test constant, a fixture or a
  computed argument. As with a literal bound, a test that reaches the owner
  only indirectly is not read (#20535).
