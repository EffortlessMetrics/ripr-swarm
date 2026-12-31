<!-- section: Fixed -->
- TypeScript: dropping a `|| !deep` guard disjunct on an early-return `if` now names `deep` instead of misreading the change as a falsy `!freezeShallow(obj)` fallback (#20455).