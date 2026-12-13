<!-- section: Fixed -->
- The `Related test` line no longer moves to a test just because it shares
  its assertion text with the test that supplies the changed boundary input.
  When two Rust tests assert with the same statement over different local
  values, `ripr check` keeps the usual ordering instead of guessing between
  them (#17731).
