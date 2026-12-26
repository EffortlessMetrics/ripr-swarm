<!-- section: Fixed -->
- Python: a changed token no longer credits `exposed` for a method when the
  test only ever runs another class's method of the same name. ripr withholds
  the credit only where it can read both sides in full: the other class's method
  computes its result from its own arguments, and the test body holds nothing
  but literals, builtins and that class. The finding then reads
  `weakly_exposed`. A wrapper class, a fixture, a loop target, a factory result
  or an inheriting subclass keeps its credit (#2379).
