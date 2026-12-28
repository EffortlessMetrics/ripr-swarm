<!-- section: Fixed -->
- Python: credit strong tests whose input reaches a changed line past an earlier
  loop or leaving `match` case when that input is a parametrized empty
  collection, a stable module or local empty container, or empty
  `set`/`list`/`range`/`iter`/comprehension/`dict.values()` forms; rows that
  still enter the loop or leaving case stay `weakly_exposed`. Mutable module
  `[]`/`{}` do not bypass `implicit_reach` from autouse fixtures or setup
  (#21452).