<!-- section: Fixed -->
- Python: a nested project's package `__init__.py` that re-exports with an
  absolute project-relative import (`from pkg.core import limit` in
  `svc/b/pkg/__init__.py`) now relates `from pkg import limit` tests of that
  project in diff checks and repository scans, when no other file is
  importable as `pkg.core` (#13737). A rival star import spelled the same way
  (`from pkg.other import *`) now withholds the re-export instead of being
  missed. A module constant read as `pricing.LIMIT` and a
  `patch("clock.time.time", ...)` target now accept the owner's
  project-relative module name under the same project-root gate (#14035).
