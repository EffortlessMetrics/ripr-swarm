<!-- section: Fixed -->
- Python: an assertion on a method's result no longer counts as noticing a
  change when the test file replaces that method outside its tests, as
  `Stats.record = fake` at module scope, in a class body, hook or fixture, or
  by handing the class to a helper of another test file
  (`install(Stats, record=fake)`). The assertion then checks the replacement
  (#22176).
