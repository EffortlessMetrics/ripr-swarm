<!-- section: Fixed -->
- TypeScript no longer reads `exposed` when a change only adds or drops one `&&` / `||` operand and no tested input is shown to make that operand decide the result: an exact assertion that reaches the owner with a `true` and a `false` input passes on both versions, so the finding reads `weakly_exposed` and names the operand (#16969).
