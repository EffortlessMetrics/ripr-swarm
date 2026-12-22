<!-- section: Fixed -->
- The `no repair start offered` line under a TypeScript or JavaScript
  `no_static_path` finding no longer summarises its Next step as "add or
  strengthen the test by hand": that Next step asks for inspection of
  existing test calls first and a new test only when none observes the
  change, and the line now says the same (#18347).
