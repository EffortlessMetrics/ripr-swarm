<!-- section: Changed -->
- `ripr check` is faster on Python projects with many files of the same name (`utils.py`, `models.py`): when RIPR looks for tests that read printed output, it reads the names a file defines once instead of once per import of every test file. A repeat check of ten commits of django went from 7.3 s to 5.6 s. No finding changes (#20592).
