<!-- section: Fixed -->
- Python: after `LIMIT = 3` becomes `LIMIT = 4`, a test that expects the new
  result is credited. Before, only a test that still expected the old result
  was. Tables with literal rows and one-line lambdas read the same way
  (#23499).
