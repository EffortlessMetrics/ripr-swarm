<!-- section: Changed -->
- `ripr check` is faster on large Python projects: a file's imports are read once when RIPR looks for tests that read printed output, and a package initializer that cannot rename an import no longer makes RIPR read every other file. No finding changes (#20592).
