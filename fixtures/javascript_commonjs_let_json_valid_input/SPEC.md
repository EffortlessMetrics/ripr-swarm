# Fixture: javascript_commonjs_let_json_valid_input

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0246
Spec: RIPR-SPEC-0108

## Given

The CommonJS owner and test file begin with a standalone `'use strict'`.
The test loads `safeParse` with a `let { safeParse } = require('../src/safe.js')` binding. The only test calls `safeParse` with valid JSON and checks the parsed object.

## When

The assignment inside the catch arm changes from `undefined` to `null`
(#17777, #17972). Run the fixture with the following command.

```bash
cargo xtask fixtures javascript_commonjs_let_json_valid_input
```

## Then

The test passes on both versions because the catch arm never runs. The finding reads `weakly_exposed` and asks for invalid JSON.

```expected-classes
probe:src_safe.js:typescript_preview:5e30c851 -> weakly_exposed
```

## Must Not

- Credit the valid input with observing a fallback it cannot reach.
- Treat a static result as evidence that Node ran the tests.
