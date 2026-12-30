<!-- section: Fixed -->
- Python: a function under a project decorator that only marks or registers it
  and returns it (jinja's `@pass_environment`) is read as if it had no
  decorator, also when the decorator is imported or stands on a method, instead
  of `static_unknown` with `decorator_indirection` (#21266).
