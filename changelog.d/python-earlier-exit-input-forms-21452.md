<!-- section: Fixed -->
- Python: credit strong tests whose input reaches a changed line past an earlier
  loop or leaving `match` case when that input is a parametrized empty
  collection, a module constant or local holding an empty collection, or empty
  `set`/`list`/`range`/`iter`/comprehension/`dict.values()` forms; rows that
  still enter the loop or leaving case stay `weakly_exposed` (#21452).