<!-- section: Changed -->
- The first `ripr check` of a large Python project is faster: a test file is read once for all its `unittest` classes, and a module once for code that can rewrite its names. No finding changes (#20592).
