<!-- section: Fixed -->
- Python: a changed string literal in a chain of string methods over a
  parameter (`name.lower().replace("_", "-")` to `.replace("_", "+")`) no
  longer reads `exposed` when every exact-value test passes a string both
  versions transform alike. It reads `weakly_exposed` and names an input the
  two versions transform differently, such as `"_"` (#17798).
