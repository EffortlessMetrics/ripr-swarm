<!-- section: Fixed -->
- Python: a test that builds a class at the boundary value no longer counts as checking a changed comparison in its `__init__` when the constructor rebinds `self` after storing the argument, for example with `from src import defaults as self`. The comparison then reads another object, so the build's argument never reaches it (#20167).
