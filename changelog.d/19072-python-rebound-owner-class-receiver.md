<!-- section: Fixed -->
- Python: a test that builds its receiver from the owner class name and then
  asserts on it no longer reads `exposed` when the test module rebinds that
  name after the import (`Stats = Other`, a later `class Stats`, a `global`
  write, a star import, `mod.Stats = Other`, or a `globals()` or `setattr`
  write that spells the name). The finding reads `weakly_exposed`; an unrebound
  class keeps `exposed` (#19072).
