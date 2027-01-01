<!-- section: Fixed -->
- TypeScript/JavaScript: an assertion that stands after a conditional `return` no longer counts when the condition reads nothing the test made (`if (load(0) > 0) return;`, `if (Date.now() > 0) return;`), because such a test can pass without running it; the finding used to read `exposed` (#23010).
