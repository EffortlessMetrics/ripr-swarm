<!-- section: Fixed -->
- JavaScript and TypeScript now treat a changed `.at()` index like a changed bracket index in loose equality assertions. Selecting `"8080"` in place of `8080` passes `assert.equal`, so the assertion alone cannot establish exact exposure (#19087).
