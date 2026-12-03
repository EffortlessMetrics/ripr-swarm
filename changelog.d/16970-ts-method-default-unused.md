<!-- section: Fixed -->
- A TypeScript class method whose changed default parameter value no related
  call lets apply (every receiver call such as `c.inc(1)` passes that
  argument) now reads `reachable_unrevealed`, like a plain function, instead
  of `exposed` (#16970).
