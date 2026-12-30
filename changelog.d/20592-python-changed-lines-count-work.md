<!-- section: Internal / CI -->
- A new test checks one Python file with 10 and with 40 changed lines and
  fails when each extra changed line makes the check read the whole file
  again, the shape that doubled Python check times in late December. It counts
  text read, not time, so a busy test runner does not decide it. The opt-in
  `ripr_work_counts` trace line has a new `python_text_bytes_read` count
  (#20592).
