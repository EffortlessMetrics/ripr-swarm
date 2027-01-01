<!-- section: Fixed -->
- Python: a test that imports a module constant from the package (`from pkg import LIMIT`, with `from .limits import LIMIT` in the package) is now credited for a change to that constant, as a test that imports it from the module already was (#23643).
