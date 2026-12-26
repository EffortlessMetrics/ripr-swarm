<!-- section: Fixed -->
- `ripr check` on a Python project no longer looks through the rest of a test
  module once for each statement in it. With a 2 MiB file of small tests, a
  check takes 2.6 seconds instead of 8.1 (#21939).
