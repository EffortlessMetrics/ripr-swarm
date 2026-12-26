<!-- section: Fixed -->
- TypeScript: a change to a `.then` fulfilment handler no longer reads `exposed` when every related test passes the promise as `Promise.reject(..)`. The handler never runs there, so the finding now reads `reachable_unrevealed` and asks for a case whose promise fulfils (#21650).
