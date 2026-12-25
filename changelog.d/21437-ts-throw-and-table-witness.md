<!-- section: Fixed -->
- TypeScript: `expect(() => parseAge(-1)).toThrow()` now earns `exposed` for a change that decides whether that call throws (#21437), and so does an exact assertion on a function that reads a changed private constant, such as one entry of a lookup table (#21439). ripr runs both versions on the tested call; a test whose result is the same on both earns nothing.
