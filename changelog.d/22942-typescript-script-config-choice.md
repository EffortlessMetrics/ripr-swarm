<!-- section: Fixed -->
- TypeScript: when a package's `test` script calls several Vitest scripts with a config each, the suggested test command takes the config that includes the related test. It used to take the first one, and Vitest then answered "No test files found" (#22942).
