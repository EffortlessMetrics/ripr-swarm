<!-- section: Fixed -->
- Python: lines that only `pyupgrade` or the `UP` rules of `ruff` rewrote
  (`"{}".format(a)` to `f"{a}"`, `super(C, self)` to `super()`, `class C(object)`
  to `class C`, `IOError` to `OSError`) are no longer reported as changed
  behavior. One such commit in click gave 63 findings and now gives 6 (#23485).
