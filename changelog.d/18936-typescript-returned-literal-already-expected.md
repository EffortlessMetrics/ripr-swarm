<!-- section: Fixed -->
- TypeScript/JavaScript: a `return <expression>` replaced by a literal
  (`return true;`) is no longer read as `exposed` when every test ripr
  relates to the function already expects that same literal. The finding reads
  `weakly_exposed` and asks for a case where the replaced expression gives
  another result. A test that expects another value, a test file the same diff
  changes, or another source file that uses the function keeps `exposed`
  (#18936).
