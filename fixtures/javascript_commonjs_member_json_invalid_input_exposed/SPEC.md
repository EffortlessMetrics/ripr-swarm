# Fixture: javascript_commonjs_member_json_invalid_input_exposed

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0246
Spec: RIPR-SPEC-0108

## Given

The CommonJS owner and test file begin with a standalone `'use strict'`.
The test loads `safeParse` with a member require binding `const safeParse = require('../src/safe.js').safeParse`. A second test passes `'{a:1}'` and expects `undefined`.

## When

The assignment inside the catch arm changes from `undefined` to `null`
(#17777, #17972). Run the fixture with the following command.

```bash
cargo xtask fixtures javascript_commonjs_member_json_invalid_input_exposed
```

## Then

The second test exercises the catch arm. Its exact assertion detects the replacement, so the finding stays `exposed`.

```expected-classes
probe:src_safe.js:typescript_preview:5e30c851 -> exposed
```

## Must Not

- Withhold credit when the test passes malformed JSON.
- Treat a static result as evidence that Node ran the tests.
