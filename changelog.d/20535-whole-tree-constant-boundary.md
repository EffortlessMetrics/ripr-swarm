<!-- section: Fixed -->
- A guard that compares a parameter with a same-file integer constant
  (`if subtotal >= DISCOUNT_THRESHOLD`) on an added line, which is every line
  of a whole-repository check (`ripr check --candidate-tree`), no longer
  reads `infection_unknown` with "ripr cannot see its value statically" when
  the related tests call the owner directly with integer literals, one of
  them enters the guard and none is the constant's value. It reads
  `weakly_exposed`, so `ripr baseline create --from-check` records the gap
  instead of `Entries: 0`. A constant ripr cannot value (declared in another
  file or more than once) and a related test that reaches the owner through
  a macro, a helper, a fixture, a test constant or a computed argument keep
  the unknown reading (#20535).
