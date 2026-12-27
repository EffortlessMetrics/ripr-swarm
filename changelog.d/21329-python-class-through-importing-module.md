<!-- section: Fixed -->
- Python: a test that uses a class or function through a module that only
  imports it (`from app import http`, then `http.Writer(...)`) now relates to
  the file that defines it. Such changes read "no test reaches this" before
  (#21329).
