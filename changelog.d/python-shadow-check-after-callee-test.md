<!-- section: Changed -->
- `ripr check` on Python is faster in files with many functions that no test
  reaches: the search for a caller behind an unreadable decorator no longer
  walks every function of the project for each pair of functions in the
  file, only for a function that names the helper. A repeat check of ten
  commits of sqlalchemy went from 21.5 s to 14.1 s. No finding changes
  (#20592).
