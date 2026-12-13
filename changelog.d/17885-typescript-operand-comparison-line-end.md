<!-- section: Fixed -->
- TypeScript/JavaScript: a comparison that ends its line (`return a >= 1` continued by `+ 2;` on the next line) is no longer read as a whole operand, so a test that already separates the old and new comparison keeps `exposed` (#17885).
