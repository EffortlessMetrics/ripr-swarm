<!-- section: Fixed -->
- TypeScript/JavaScript: a `return <expression>` replaced by a literal
  (`return true;`) is no longer read as `exposed` when every assertion the
  related tests make on the function is an exact check expecting that same
  literal. The finding reads `weakly_exposed` and asks for a case whose input
  the replaced expression gives another result (#18936).
