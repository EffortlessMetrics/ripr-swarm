<!-- section: Fixed -->
- Python: a changed private method that a tested public method calls no longer
  reads "ripr found no Python test that references" when the test gets its
  object from a fixture, a helper method or a class attribute. The finding names
  the test and the method it calls. (#23565)
