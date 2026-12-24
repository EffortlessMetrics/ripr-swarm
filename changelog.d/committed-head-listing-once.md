<!-- section: Fixed -->
- Performance: a committed-history check (`--base`, or the clean-tree `HEAD~1` fallback) no longer starts one `git ls-tree` for every path it looks up once the tree holds an ignored or dirty path such as `node_modules/`. It lists `HEAD` once, with the same results (#20414).
