<!-- section: Fixed -->
- A JavaScript test that loads the module in a hook, as in Jest's
  `let P; beforeEach(() => { jest.resetModules(); P = require('../index'); })`,
  now relates `P.check(...)` to the module's `check` instead of reading
  `no_static_path`. It applies only when every write of `P` assigns that one
  literal `require()`; a stub, a second module, or a parameter or inner
  declaration that shadows `P` leaves it unlinked (#17781).
