<!-- section: Fixed -->
- Python preview: a test that only observes the size of a recorded
  private container (`len(self._seen)`, or a helper returning it) no
  longer confirms a change to the recorded value when both sides use the
  same sequence mutator (`append`, `appendleft` or `insert`); ripr reports
  the missing value discriminator instead of `exposed`. Size assertions
  still observe set collisions. Derived reads such as `len(str(self._seen))`
  and shadowed or unknown `len` bindings keep the existing verdict (#16569).
