<!-- section: Fixed -->
- Python: a `pytest_ignore_collect` hook that decides from the file name, such as
  boltons' version markers, no longer withholds credit from the test files it
  leaves alone. When it may skip the test, the next step names the hook
  (#20476).
