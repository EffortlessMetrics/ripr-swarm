<!-- section: Fixed -->
- Python: a changed line that no tested input reaches no longer reads `exposed`
  when the function first assigns a call that takes the parameter and another
  argument (`value = lookup(word, table)`), or when the test takes its inputs
  from a loop over rows written in place (`for word, expected in (("cats",
  "cat"), ...)`). Both read `weakly_exposed`, naming the input to add. A file with a `match`
  statement keeps the earlier reading of such a call (#23254).
