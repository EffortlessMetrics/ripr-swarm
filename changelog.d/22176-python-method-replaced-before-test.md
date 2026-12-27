<!-- section: Fixed -->
- Python: a method the test file replaces before the test runs no longer reads
  as tested. `Stats.record = fake` at module scope, in a class body or in a
  setup hook or fixture, and a helper of another test file that is handed the class
  (`install(Stats, record=fake)`), now withhold the credit, because the
  assertion checks the replacement (#22176).
