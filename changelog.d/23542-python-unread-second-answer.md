<!-- section: Fixed -->
- Python: a test that passes with the old and with the new line no longer reads
  as noticing the edit because of a weak check beside the exact one
  (`assert f(5) > 3` with `assert f(0) == 0`, a bare `f(5)`). The finding names
  the call and the exact check to add (#23542).
