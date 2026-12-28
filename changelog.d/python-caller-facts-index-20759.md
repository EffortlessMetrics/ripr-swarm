<!-- section: Fixed -->

- Precompute Python cross-module caller facts and same-module callee lookups once per run so changed functions with no related test in large modules no longer rescan every owner on each probe (#20759).