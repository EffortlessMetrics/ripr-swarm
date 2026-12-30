<!-- section: Changed -->
- Python: a newly added statement or condition that is wrapped over several
  lines is now one finding instead of one per line. It shows the whole
  statement and its line range, such as `demo.py:2-5`. Lines keep their own
  findings when only part of the statement is new, or when ripr reads its
  lines differently (#21522).
