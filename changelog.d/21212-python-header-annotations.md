<!-- section: Fixed -->
- Python: a function header whose edit changes only type annotations or line breaks is no longer reported as a change that needs a test, also when the edit joins or splits its lines. A name added to `__all__` stays quiet when the module has `def __dir__(): return __all__` (#21212).
