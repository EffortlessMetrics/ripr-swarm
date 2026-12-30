<!-- section: Fixed -->
- TypeScript preview: a test that runs every function of an index file through
  a cast (`(lib as any)[key](5)`), a spread copy, `Reflect.get` or a helper
  keeps its credit for a changed function that it never names (#23066).
