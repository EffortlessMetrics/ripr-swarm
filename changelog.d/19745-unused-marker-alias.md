<!-- section: Fixed -->
- Python: an unused alias from `dataclasses` or `typing` (`from dataclasses import dataclass, field as f` with no `f(...)`) no longer stops the constructor boundary rows, so a test set that never builds the class at the changed boundary reads `weakly_exposed` with the missing input named instead of `exposed`. An alias the file spells again still abstains (#19745).
