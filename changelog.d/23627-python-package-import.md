<!-- section: Fixed -->
- Python: a test that imports a class or function from the package (`from pkg import Cap`, handed on by `__init__.py`) gets the same credit as one that imports it from its module, also for boundaries read from the constructor, stored fields, private helpers and environment defaults. (#23627)
