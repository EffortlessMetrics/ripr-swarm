<!-- section: Fixed -->

- Precompute Python cross-module caller facts, same-module callee lookups, and enclosing-function definition maps once per run so changed functions with no related test in large modules no longer rescan every owner on each probe (#20759).