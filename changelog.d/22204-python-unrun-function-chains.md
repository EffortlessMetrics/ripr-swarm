<!-- section: Fixed -->
- Python: unused functions in a test file that only call each other, or one that calls itself, no longer turn a test that cannot tell the versions apart `exposed`, and a file that merely calls `os.mkdir()` is no longer read as one that looks its own names up with `dir()` (#22204).
