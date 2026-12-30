<!-- section: Fixed -->
- Python: an edit such as `max(n, 0)` to `max(n, 1)` no longer reads `exposed`
  when every tested call returns the same value from both versions, as
  `assert f(5) == 5` does. The same holds for a comparison of a computed value,
  such as `x + 1 > 1000` to `x + 1 >= 1000` tested with `f(3)`, and for conditions
  with `and` or `or`. ripr evaluates the old and the new function on each
  call and reports `weakly_exposed` with an input that tells them apart, such as
  `n == 0` (#21137). A call it cannot evaluate leaves the class as it was, and so
  does an edit for which ripr finds no such input, such as `a * b` to `b * a`.
