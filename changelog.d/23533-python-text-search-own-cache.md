<!-- section: Fixed -->
- Python: a tested message keeps its credit on the second run. ripr found the
  changed text in its own cache, in a saved ripr report, in a diff saved in the
  project root, in coverage's `htmlcov` or in a virtual environment, and no
  longer credited the test that requires it (#23533).
