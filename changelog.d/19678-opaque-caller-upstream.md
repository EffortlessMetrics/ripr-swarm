<!-- section: Fixed -->
- Python: a helper reached only through an opaque-decorated caller now names
  the `decorator_indirection` limit when a test calls a function further up
  the same-file call chain (`test -> entry -> decorated -> helper`), instead of
  reading as `no_static_path`. The limit names the decorated function and its
  decorator, and the decorator still grants no reach (#19678).
