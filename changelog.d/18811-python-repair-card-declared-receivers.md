<!-- section: Fixed -->
- Python method repair suggestions now start from a test whose receiver is annotated with the changed class, a module global built from it, an instance of a subclass that keeps the method, or a classmethod result that returns `cls(...)`. Receivers that cannot be traced to the class, such as an unannotated factory or a loop element, still get no suggestion. (#18811)
