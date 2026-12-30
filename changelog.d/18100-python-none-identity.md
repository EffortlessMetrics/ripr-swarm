<!-- section: Fixed -->
- Python recognizes `assert validate(code) is None` as an exact check of the
  call result and credits it when the checked literal input returns None on one
  version and raises an ordinary builtin exception or returns a different literal
  on the other; a raise that would skip the test is not counted (#18100 J2).
