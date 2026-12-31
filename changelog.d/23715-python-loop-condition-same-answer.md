<!-- section: Fixed -->
- Python: an edited `if` condition on a loop element (`if x > 10:` to
  `if x >= 10:` inside `for x in xs:`) no longer reads `exposed` when every
  element the tests pass gets the same answer from the old and the new
  condition. It reads `weakly_exposed` and asks for an element the two
  decide differently (#23715).
