<!-- section: Fixed -->
- Python: a boundary change that a related test already calls with an input
  the edit treats differently, under an uncredited truthiness assertion
  (`assertFalse(f(..))`, `assertTrue(f(..))`, `assert f(..)`,
  `assert not f(..)` on an owner not provably returning `bool`), no longer
  gets a ready repair card, pilot "Python repair is ready" or `ripr agent
  repair` start. The finding stays `weakly_exposed` and discloses that the
  test may already catch the change; the assertion itself stays uncredited
  (#17344).
