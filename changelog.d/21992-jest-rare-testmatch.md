<!-- section: Fixed -->
- Rare Jest `testMatch` glob spellings with brace or `@(...)` groups no longer
  give coverage credit to files Jest skips, and deep or `?` segment patterns
  Jest runs are read again relative to the config (#21992).