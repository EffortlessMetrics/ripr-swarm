<!-- section: Changed -->
- `ripr check` on Python is faster on large files: two per-line readings no
  longer redo whole-file work. The "can this function run again inside one
  call" reading blanks strings and comments once per file instead of once per
  function, and the "can a raise follow this line" reading uses the shared
  parse and a line index instead of copying the parsed file and counting
  lines from the top. A warm check of a 19-file diff in `pandas-dev/pandas`
  went from 13.5 s to 11.1 s, pytest from 3.1 s to 2.3 s and sqlalchemy from
  9.4 s to 8.2 s. No finding changes (#20592).
