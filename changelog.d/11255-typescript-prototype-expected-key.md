<!-- section: Fixed -->
- TypeScript and JavaScript `toEqual`, `toStrictEqual` and `toMatchObject`
  checks now treat a `__proto__` setter in a flat expected object as dynamic,
  just as they do for a nested object (#11255).
