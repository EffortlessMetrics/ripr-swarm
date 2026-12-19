<!-- section: Fixed -->
- The test `ripr agent stub` prints for a Rust match on tuple-parameter fields, which binds each argument with `let a = (3, None);` before calling the owner, now confirms the arm it selects instead of leaving the finding `weakly_exposed`; a name bound more than once is not resolved (#17419).
