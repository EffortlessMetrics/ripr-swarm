<!-- section: Fixed -->
- TypeScript: an added or dropped additive term is no longer credited as `exposed` by a call whose arguments take an earlier `return` or `throw` guard of the owner, because the changed line never runs for that call; the finding reads `weakly_exposed` unless a tested call provably passes every earlier exit (#18186).
