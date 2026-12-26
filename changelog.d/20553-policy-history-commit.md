<!-- section: Fixed -->
- `ripr policy history --commit HEAD` now records the full commit id that `HEAD` names instead of the word `HEAD`, so a history entry still points at its revision later; a value that names no commit is refused, and a full commit id is kept as typed even in a shallow checkout. (#20553)
