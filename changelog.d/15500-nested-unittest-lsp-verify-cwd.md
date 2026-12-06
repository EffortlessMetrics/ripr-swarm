<!-- section: Fixed -->
- A nested Python project's `unittest` verify route now runs from the project
  directory (`(cd -- py && python -m unittest tests.test_price...)`) like the
  pytest route (POSIX; on Windows both routes stay root-relative), and the
  editor's copy-verify action binds a nested project's
  command to its directory or copies nothing (#15500).
