<!-- section: Fixed -->
- Python: a module that imports `dataclasses` and also binds that name to another module in the same statement (`import dataclasses, local_wrappers as dataclasses`) is no longer read as using the standard `dataclass` decorator (#19745).
