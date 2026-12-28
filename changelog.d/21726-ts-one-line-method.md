<!-- section: Fixed -->
- TypeScript: a method written on one line that returns a comparison (`ok(a, min) { return a >= min; }`) is read like the same method over several lines. A test with equal arguments now counts for it, where the finding read weak before (#21726).
