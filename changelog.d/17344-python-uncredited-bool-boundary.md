<!-- section: Fixed -->
- Python checks no longer offer a repair card, an `agent repair` start or a
  pilot repair for a changed comparison when an existing `assertFalse(owner(x))`,
  `assertTrue(owner(x))` or `assert not owner(x)` already calls the owner with
  the input the edit splits on. The finding stays weak, names that assertion,
  and says to run that test against the change first (#17344). A unittest
  class whose asserts may have been replaced keeps its card.
