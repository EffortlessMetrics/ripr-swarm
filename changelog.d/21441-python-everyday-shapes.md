<!-- section: Fixed -->
- Python: `assert f(x) is want` with a `True`/`False` table column counts as an
  exact check, a swapped member of a tuple needs a test of either value, and a
  dict of the same name in another module no longer hides the credit (#21439,
  #21441).
- Python: a test whose input an earlier branch takes no longer counts as
  noticing a change to a later `elif` condition (#21441).
