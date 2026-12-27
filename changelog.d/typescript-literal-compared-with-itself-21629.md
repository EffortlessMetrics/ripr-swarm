<!-- section: Fixed -->
- TypeScript preview: an assertion that compares a literal with that same literal
  (`plural(0); expect("0 items").toEqual("0 items")`) no longer makes a change
  read `exposed` when the assertions that do check the function's result give
  the same answer before and after it; the finding reads `weakly_exposed`
  (#21629).
