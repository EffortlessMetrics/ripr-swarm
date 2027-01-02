<!-- section: Changed -->
- `ripr check` on Python is faster when a function has many changed lines: whether the function runs again inside one call is worked out once per function, and the readers of a changed line share one line index of the file. No finding changes (#20592).
