<!-- section: Fixed -->
- TypeScript: a change to an exported module `const` (such as a lookup set) that an exported function of the same module reads in its body or through a default parameter now reads `static_unknown` with the reader's tests related, instead of the confident `no_static_path`. The reach stays a closure entry, so it never credits `exposed` or `weakly_exposed` (#18431).
