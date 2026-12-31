<!-- section: Fixed -->
- Python: in a monorepo whose packages have no `src/` folder, a test that imports a changed function through its own package's `__init__.py` (`from liba import scale` in `libb/__init__.py`, `from libb import scale` in the test) is now credited. (#22752)
