<!-- section: Fixed -->
- TypeScript preview no longer credits a test just because it calls the
  changed comparison at its boundary. When the preview can evaluate both
  versions, it checks whether the expected value distinguishes them and
  whether a promise assertion receives a plain return (#22431).
