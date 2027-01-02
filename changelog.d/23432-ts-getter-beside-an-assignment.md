<!-- section: Fixed -->
- TypeScript: a getter keeps its tests when a test also sets the property (`expect(c.ttl).toBe(5); c.ttl = 9; expect(c.ttl).toBe(9)`). ripr used to report that no test reaches the getter. (#23432)
