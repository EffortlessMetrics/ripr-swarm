<!-- section: Fixed -->
- TypeScript and JavaScript: a call such as `_.replace(['a'], null, fn)` in a
  test file no longer counts as a stub of every function the file tests, which
  hid those functions' tests (#20913).
