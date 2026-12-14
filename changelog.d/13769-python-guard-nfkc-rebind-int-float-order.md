<!-- section: Fixed -->
- Python: a guarded line no longer reads "no related test input enters the
  guarding arm" when the guard's parameter is rebound through a non-ASCII
  spelling of its name (a fullwidth or mathematical-script `kind`, which
  Python treats as `kind`), or when the guard orders an integer beyond
  2**53 against a float (`kind > 9007199254740992.0` with the input
  `9007199254740993`). Both gave a gap and advice for a test that already
  catches the edit (#13769).
