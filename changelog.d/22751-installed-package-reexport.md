<!-- section: Fixed -->
- Python: in a monorepo whose packages have no `src/` folder, a test in one package that imports what another package's `__init__.py` re-exports (`from liba import scale`) is now credited. (#22751)
