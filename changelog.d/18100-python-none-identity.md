<!-- section: Fixed -->
- Python recognizes `assert validate(code) is None` as an exact check of the
  call result and credits it when the checked literal input returns None on one
  version and raises or returns a different literal on the other (#18100 J2).
