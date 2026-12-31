<!-- section: Fixed -->
- Python: one test that patches a method by its full name
  (`patch("pkg.mod.Class.method")`) no longer hides the other tests of that
  class, which read "no test path" or lost their credit. (#23545)
