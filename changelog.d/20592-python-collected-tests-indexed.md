<!-- section: Changed -->
- `ripr check` on a Python project with many tests is faster when functions change that many test files use: a test file's functions are compared with the tests of that file, not with every test of the project. No finding changes (#20592).
