<!-- section: Fixed -->
- Python: a test in one project of a monorepo that imports another project's flat-layout package by its installed name (`from liba.mathx import is_adult`) now gets the same direct credit as a src-layout package, and a test that imports a same-named module of its own project no longer counts as a related test for the other project's function (#17534).
