<!-- section: Fixed -->
- TypeScript receivers built with type arguments (`new LruCache<number>(2)`, `new C<Map<string, T[]>>(...)`) now relate to the class's methods like `new C(...)` in the relation and receiver-binding matchers; non-type content between the name and `(` still fails closed (#18093).
