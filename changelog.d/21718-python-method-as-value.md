<!-- section: Fixed -->
- Python: a method that its class passes on as a value, such as
  `json.loads(text, object_hook=self._revive)` or
  `super().__init__(self._check)`, is no longer reported as having no test
  when a test builds the class. ripr now says that it cannot tell whether the
  test runs the method (#21718).
