<!-- section: Fixed -->
- Python: a changed token seen on another class's same-named method no longer
  credits `exposed` for a method owner. When every call of the method that an
  assertion rests on runs on a class that defines the method itself (a
  workspace class the test imports, or a plain class in the test file), the
  finding reads `weakly_exposed`. A receiver ripr cannot name, such as a loop
  target, a parametrized argument, a factory result or a subclass that inherits
  the method, keeps its credit (#2379).
