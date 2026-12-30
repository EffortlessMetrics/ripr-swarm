<!-- section: Changed -->
- `ripr check` on Python is faster on large files: two per-line readings no
  longer redo whole-file work. The "can this function run again inside one
  call" reading blanks strings and comments once per file instead of once per
  function, and the "can a raise follow this line" reading uses the shared
  parse in place instead of copying the parsed file for every line. A repeat
  check of a 19-file diff in `pandas-dev/pandas` went from 24.5 s to 22.3 s
  and pytest from 6.4 s to 5.8 s. No finding changes (#20592).
