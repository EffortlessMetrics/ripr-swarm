<!-- section: Changed -->
- `ripr check` on a large Python project that uses `unittest` is faster: test files are no longer parsed for a rule that cannot apply, and files with imported pytest marks are parsed on several cores. No finding changes (#20592).
