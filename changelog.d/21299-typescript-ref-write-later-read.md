<!-- section: Fixed -->
- TypeScript: in a Vue composable, a changed write to a `ref` (`sidebar.value = value`) no longer reads `exposed` when no test reads the ref after the write ran. One test that calls `toggle()` and another that reads `sidebar` do not add up to a check of what `toggle()` writes. The finding reads `weakly_exposed` and names the member to assert after the call (#21299).
