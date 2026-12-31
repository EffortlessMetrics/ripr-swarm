<!-- section: Fixed -->
- TypeScript: editing a number that the returned value hides, such as `(n > 3 ? n * 2 : 0) * 0`, `(..) && 5` or the default in `({ a = 4 }) => !a`, no longer counts as noticed by an exact assertion that passes on both versions. RIPR now says that it found no input that tells the versions apart, instead of asking for one (#23613).
