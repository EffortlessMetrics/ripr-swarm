<!-- section: Fixed -->
- TypeScript: when a function's own tests miss an edit but a test asserts on a function that calls it, the finding reads `static_unknown`, names the caller and offers no repair. Before, it read `weakly_exposed` and asked for a test the project may already have (#21048).
