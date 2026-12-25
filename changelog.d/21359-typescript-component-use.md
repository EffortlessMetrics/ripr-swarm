<!-- section: Fixed -->
- TypeScript: a function component, or a helper it calls, now relates to a test that renders `memo(...)` of its parent, or a class component above it, in another file. The finding reads `static_unknown` and names the rendered component instead of `no_static_path` (#21359).
