<!-- section: Fixed -->
- Python: a predicate boundary changed in `__init__` or a plain `@dataclass`'s `__post_init__` is now judged against the constructor calls in tests. `Config(retries=...)` binds `__init__`'s parameters (and `self.retries` set from them) or the dataclass fields, so a strong assertion no longer reads `exposed` when no constructed value sits on the changed boundary (#17850).
