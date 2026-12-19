<!-- section: Fixed -->
- TypeScript: a dropped or changed array `sort` / `toSorted` no longer reads `exposed` when the only test calls the function with a literal array on which both versions return the same array (an input that is already sorted). It reads `weakly_exposed` with the existing reason; an unsorted input keeps `exposed` (#19680).
