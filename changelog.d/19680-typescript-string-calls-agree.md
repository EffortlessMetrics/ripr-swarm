<!-- section: Fixed -->
- TypeScript: a `replaceAll` edited to `replace`, or a changed `slice` bound, no longer reads `exposed` when the only test calls the function with a literal string on which both versions return the same value (one match, or a string shorter than both bounds). It reads `weakly_exposed` with the existing reason; an input the edit changes keeps `exposed` (#19680).
