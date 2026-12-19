<!-- section: Fixed -->
- TypeScript and JavaScript `toEqual` and `toStrictEqual` checks now treat a
  `__proto__` setter in a flat expected object as dynamic, just as they do for
  a nested object (#11255). `toMatchObject` is unchanged: it reads the listed
  own fields beside the setter.
