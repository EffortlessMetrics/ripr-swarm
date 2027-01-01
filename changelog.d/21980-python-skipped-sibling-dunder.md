<!-- section: Fixed -->
- Python: a skipped or `xfail` test beside a running one no longer turns the "cannot tell" reading of a changed special method (`__getitem__`, `__contains__`, `__enter__`) into a gap that asks for the exact check the running test already has (#21980).
- Python: a changed condition over a list, such as `item % 2 == 0` in a loop or `len(items) > 2 and items[0] == 1`, reads `exposed` when a strong test passes a written list on which the function gives different results with the old and the new condition. A list on which both agree still reads `weakly_exposed` (#21980).
