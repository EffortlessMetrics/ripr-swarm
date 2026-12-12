<!-- section: Fixed -->
- `ripr check` no longer reports a weak boundary input for a one-line
  receiver predicate such as `fn is_zero(&self) -> bool { self.0 == 0 }` when a
  test builds the receiver with a constructor that provably stores the
  boundary unchanged (`ByteSize::b(0).is_zero()`, `ByteSize(0).is_zero()`). A
  constructor that transforms its argument is evaluated, and a test that only
  uses non-boundary receivers still reads weak (#17810).
