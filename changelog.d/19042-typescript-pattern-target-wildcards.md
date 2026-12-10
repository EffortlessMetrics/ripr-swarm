<!-- section: Fixed -->
- TypeScript/JavaScript: a `package.json` `imports` or workspace `exports` pattern whose target repeats the wildcard (`"#feature/*": "./src/*/index-*.js"`) now substitutes the captured subpath into every `*`, as Node does, so a test importing `#feature/foo` relates to `src/foo/index-foo` instead of staying unrelated (#19042).
