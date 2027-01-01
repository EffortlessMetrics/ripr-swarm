<!-- section: Internal / CI -->
- The integration suite membership check now also reads the flaky-test and
  test-time ledgers and refuses a test id that names a suite member's old
  program; the one such record (`python-repair-attempt-rebuilt-binary`) now
  names `suite_python` (#12914).
