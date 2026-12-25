<!-- section: Changed -->
- `ripr check` on Python is a little faster on large projects: the text scan
  that asks whether a statement such as `for`, `as`, `def` or `import` binds a
  name now starts from the name instead of searching each test body once per
  keyword. A warm check of a 19-file diff in `pandas-dev/pandas` went from
  14.6 s to 13.5 s; sqlalchemy, django and pytest are 3 to 4% faster. No
  finding changes (#20592).
