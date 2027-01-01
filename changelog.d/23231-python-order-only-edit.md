<!-- section: Fixed -->
- Python: a change of order only (`return sorted(xs)` to `return list(xs)`) no
  longer reads as noticed when every test sorts the result or makes it a set
  first (#23231).
