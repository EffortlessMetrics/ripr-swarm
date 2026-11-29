<!-- section: Fixed -->
- Python preview: a test that only observes the size of a recorded
  private container (`len(self._seen)`, or a helper returning it) no
  longer confirms a change to the recorded value when the edit records
  one value either way; ripr reports the missing value discriminator
  instead of `exposed` (#16569).
