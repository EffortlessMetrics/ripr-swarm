<!-- section: Fixed -->
- Python: a module that unpacks an object's attributes (`f(**ops.__dict__)`, `f(**vars(ops))`) anywhere no longer hides the tests that reach a private helper through its callers. Such a helper read `no_static_path` with advice to add a test, even though tests already call it through a public function (#17645).
