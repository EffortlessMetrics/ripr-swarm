<!-- section: Fixed -->
- Performance: a committed-history check (a committed diff, or the clean-tree `HEAD~1` fallback) no longer starts one `git ls-tree` for every path it looks up (with or without `--base`) once the tree holds an ignored or dirty path such as `node_modules/`. It lists `HEAD` once, with the same results (#20414).
