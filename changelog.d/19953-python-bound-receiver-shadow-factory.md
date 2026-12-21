<!-- section: Fixed -->

- Python: refuse method credit when a test binds a local to the owner's class but a nested function parameter shadows that name, or when a `@classmethod` alternate constructor is rebound in the class body (`make = Rival`), so `owner_method_bound_locals` and `instance_factories` stay fail-closed (#19953).