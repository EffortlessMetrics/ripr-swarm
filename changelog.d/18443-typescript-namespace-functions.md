<!-- section: Fixed -->
- TypeScript recognizes exported functions in runtime namespaces reached by
  calls such as `Result.combine(...)`. Calling a namespace function can now
  reach an imported helper through the existing bounded module-call reading
  (#18443).
