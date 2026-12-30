<!-- section: Fixed -->
- TypeScript: a counted loop that only reads an input, such as `for (let i = 0; i < x; i++)`, no longer makes a later `x > 1000 && on` read `exposed` for a test far from the boundary (#21365).
- TypeScript: a changed `? :` threshold or arm, or a changed string length check, no longer reads `exposed` for a call that may have left through a `return` or `throw` in or after a loop above it, unless the test pins a value that exit cannot give (#21365).
