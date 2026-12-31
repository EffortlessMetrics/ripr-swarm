<!-- section: Fixed -->
- Python: an edit inside one element of a returned list, tuple or dict no
  longer reads `exposed` when tests only take the `len`, `sum`, `sorted`,
  `min`, `max` or `set` of that element (`sum(pairs(3, 5)[0])` for `(a, b)`
  to `(b, a)`), and a change to the letter case of a format string's text no
  longer reads `exposed` through `.lower()`, `.upper()` or `.title()`
  (#20425, #20313).
