<!-- section: Fixed -->
- The editor's "Write targeted test: open best related test" action and
  **ripr: Start Current Repair** no longer open a test that only asserts on a
  token the changed function also names, such as a doctest for another
  `LevelFilter` method beside a changed `LevelFilter::max`. With no test that
  calls the change, Start Current Repair now says why it cannot start instead
  of jumping to an unrelated test (#18052).
