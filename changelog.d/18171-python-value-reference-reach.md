<!-- section: Fixed -->
- A Python function that a reached same-module function uses as a value (a dispatch-dict entry, a `functools.partial` argument, a callback) no longer reads a silent `no_static_path` that tells the user to add a test that calls it. The finding stays `no_static_path` with no credit but names a transitive-reach limitation (#18171).
