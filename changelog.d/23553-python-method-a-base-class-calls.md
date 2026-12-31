<!-- section: Fixed -->
- Python: a changed method that a base class calls by itself no longer reads
  "ripr found no Python test that references" when a test uses its class. That
  covers a base class in another file of the project, also for a mixin, and
  standard-library hooks such as `JSONEncoder.default`, `NodeVisitor.visit_Name`
  and `Thread.run`. The missing line names the base class and says that the test
  may run the method. (#23553)
