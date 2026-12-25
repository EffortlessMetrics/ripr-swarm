<!-- section: Fixed -->
- Python: a test that reads only a part of a result, such as `f(1, 2, 3)[-1]`
  or `len(f(x))`, no longer makes an edit read `exposed` when that part is the
  same in both versions. This holds after `append`, `pop` or `[::-1]` moved the
  items of a list literal too. ripr runs the whole test on both versions and
  asks for an assertion on the whole result (#20639).
