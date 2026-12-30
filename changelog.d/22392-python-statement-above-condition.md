<!-- section: Fixed -->
- Python: a log line or an unrelated local between an early guard and a changed
  comparison (`print(n)`, `out = []`) no longer lets a test that ignores the
  result count as testing the comparison (#22392).
