<!-- section: Fixed -->
- TypeScript preview: a pass-through instance factory no longer relates a test
  whose passed object can carry an overriding member, including an overriding
  test-file subclass or `Object.create`; primitive inputs, exact fresh
  instances, and subclasses proven to inherit the member unchanged keep their
  reading (#21066).
