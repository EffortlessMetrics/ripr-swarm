<!-- section: Fixed -->
- Python: a changed warning or log message no longer reads `exposed` from a test
  that only checks the function's result. This now covers `warnings.warn`, calls
  written over several lines, and a local that only such calls read. A related
  test that may look at warnings, logs or output keeps the credit (#21450).
