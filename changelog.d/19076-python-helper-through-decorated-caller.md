<!-- section: Fixed -->
- Python: a private helper reached only through a decorated caller no longer
  reads a silent `no_static_path`. A caller wrapped by an imported
  `functools` memoization decorator or by a same-file wrapper that forwards the
  call unchanged is followed (the finding reads `weakly_exposed`); a caller
  behind any other decorator names a `decorator_indirection` limit instead and
  never earns reach (#19076).
