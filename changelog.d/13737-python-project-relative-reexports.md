<!-- section: Fixed -->
- Python: a nested project's package `__init__.py` that re-exports with an
  absolute project-relative import (`from pkg.core import limit` in
  `svc/b/pkg/__init__.py`) now relates `from pkg import limit` tests of that
  project in diff checks and repository scans, when no other file is
  importable as `pkg.core`, no plain `pkg.py` shadows the package, and the
  run's file inventory is complete (#13737). A rival star import now
  withholds the re-export instead of being missed when it is spelled
  project-relatively (`from pkg.other import *`) or when its source binds the
  name by an import or assignment (`from .rival import limit`). A module constant read as `pricing.LIMIT` and a
  `patch("clock.time.time", ...)` target now accept the owner's
  project-relative module name under the same project-root gate, and never
  read a package that only re-exports the owner's class as its defining
  module (#14035).
