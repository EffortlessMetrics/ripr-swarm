<!-- section: Fixed -->
- Python: a delta token observed on another class's same-named method no
  longer credits `exposed` through the changed-sink-token path. A method owner
  now credits only when the test holds a receiver statically bound to the
  owner (bound call, inline-constructed owner instance, or classmethod), so
  `formatter.validate(...)` on an unrelated object no longer reads as
  owner-tied evidence. Free functions keep module-import identity, and the
  `__call__`/`__init__` construction shapes keep their positive credit (#2379).
