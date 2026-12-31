<!-- section: Changed -->
- `ripr check` reads very large TypeScript classes faster: the members a class replaces on `this` and the methods it calls there are found in one pass over its text (#11613).
