<!-- section: Fixed -->
- A whole-repository check (`ripr check --candidate-tree`) of a guard that
  compares a parameter with a same-file integer constant
  (`if subtotal >= DISCOUNT_THRESHOLD`) no longer reads `infection_unknown`
  with "ripr cannot see its value statically" when a test input enters the
  guard and none sits on the constant's value. It reads `weakly_exposed`, as
  the same guard does with the literal spelled and as the diff route already
  does, so `ripr baseline create --from-check` records the gap instead of
  `Entries: 0`. A constant ripr cannot value (declared in another file or
  more than once) and the constant's value passed as a different parameter
  keep the unknown reading (#20535).
