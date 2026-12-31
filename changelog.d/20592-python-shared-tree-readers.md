<!-- section: Changed -->
- `ripr check` on Python is faster when a large file has many changed lines: the readers of a changed line share the parsed file instead of copying it each, and the file before the edit is parsed for a constructor argument only when the answer can depend on it. No finding changes (#20592).
