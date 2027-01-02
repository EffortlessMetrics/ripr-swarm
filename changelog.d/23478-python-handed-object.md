<!-- section: Fixed -->
- Python: ripr no longer says that no test reaches a method when a test hands an object of its class to other code that calls a method of that name, such as `run(First(), 1)` with `spec.agg(..)`. It now says that it cannot tell, and names the call (#23478)
