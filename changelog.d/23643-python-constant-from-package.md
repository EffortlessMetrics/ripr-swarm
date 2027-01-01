<!-- section: Fixed -->
- Python: a test that imports a module constant from the package (`from pkg import LIMIT`, with `from .limits import LIMIT` in the package) is now credited for a change to that constant. A `global` declaration that is not first on its line (`def f(): global name`) is now read, for functions too (#23643).
