<!-- section: Changed -->
- `ripr check` on Python is faster on large files: the "can this function run
  again inside one call" reading blanks strings and comments once per file
  instead of once per function and skips a caller line that names neither the
  function nor its class, and the "can a raise follow this line" reading
  looks only at the lines of the statement instead of walking the file to
  them. A repeat check of ten commits of `pandas-dev/pandas` went from 18.1 s
  to 16.5 s and pytest from 4.2 s to 3.6 s. No finding changes (#20592).
