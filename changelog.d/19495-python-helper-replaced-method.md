<!-- section: Fixed -->
- Python: an assertion on a method that a helper the test calls replaces on the receiver (`prepare(counter)` with `def prepare(obj): obj.bump = ...`, followed through same-module helpers and same-class `self.` helpers) no longer reads `exposed`; it reads `weakly_exposed`, as the same replacement written in the test body already did (#19495).
