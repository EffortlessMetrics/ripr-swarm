<!-- section: Fixed -->
- TypeScript preview: an assertion that passes on both versions of an edit no
  longer reads `exposed` because the test names the function another way: a
  renamed or default import, `const up = require("./up")`, a member of the
  required module, or a function in a TypeScript namespace; nor because the
  same test also asserts something unrelated (#22766). A renamed default
  import or whole `require` now gets credit for an input that reaches a changed
  condition or local (#22743).
