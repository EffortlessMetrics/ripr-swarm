<!-- section: Fixed -->
- Python preview no longer reads `exposed` for an edit inside a guard body
  that every loop-driven test input leaves untaken (`if index < 0: index += n`
  edited under `for i, ch in enumerate("abcde")`), or for a dropped
  `next(it, None)` default no test input exhausts. On more-itertools
  `f661ed5a` both passed real pytest on the edit. A negative input, or a
  literal sequence short enough to exhaust the iterator, keeps `exposed`
  (#18201).
