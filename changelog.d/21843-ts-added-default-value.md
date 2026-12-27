<!-- section: Fixed -->
- TypeScript: a default value added to a parameter (`ms: number` to `ms = 1000`), or removed from one, no longer reads as tested when every test call passes that argument; the finding asks for a call that omits it, or for a removed default, for one only if callers may still omit it (#21843).
