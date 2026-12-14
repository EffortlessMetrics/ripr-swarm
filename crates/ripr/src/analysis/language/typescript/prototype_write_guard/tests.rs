#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{prototype_writes, prototype_written_dynamically as written};

#[test]
fn prototype_shaped_writes_are_recognised() {
    for src in [
        "const p = N.prototype; const k = 'first'; p[k] = f;",
        "Object.assign(N.prototype, { first });",
        "const m = 'first'; sinon.stub(N.prototype, m);",
        "jest.spyOn(N.prototype, `fir${'st'}`);",
        "N.prototype.constructor = Sub;",
        "N.prototype = {};",
        "Object.setPrototypeOf(inst, { first });",
        "inst.__proto__ = { first };",
        "Object.assign(Object.getPrototypeOf(inst), { first });",
        "Object.getPrototypeOf(inst)[k] = f;",
        "const q = N.prototype; const p = q; p[k] = f;",
        "const { prototype: p } = N;",
        // #18322: a read-only name reached through an alias or a rebound
        // receiver is the mutator it aliases.
        "const create = Object.assign; create(N.prototype, { first: () => 42 });",
        "const Object = { create: Reflect.set }; Object.create(N.prototype, { first });",
        "const assert = { equal: Object.assign }; assert.equal(N.prototype, { first });",
        "import assert from './patch'; assert.equal(N.prototype, { first });",
        "helpers.Object.create(N.prototype, { first });",
        // #18840 review: only an unrebound intrinsic method is borrowed.
        "const Object = { prototype: { toString: { call: Object.assign } } };\nObject.prototype.toString.call(N.prototype, { first });",
    ] {
        assert!(written(src), "{src}");
    }
}

/// #18840 review: a string-literal key names the one member written, so it
/// is recorded by name instead of withholding every method.
#[test]
fn a_literal_key_names_only_that_member() {
    for src in [
        "Object.defineProperty(N.prototype, 'first', { value: f });",
        "N.prototype['first'] = f;",
        "const p = N.prototype; p[\"first\"] = f;",
        "Reflect.set(N.prototype, 'first', f);",
        "jest.replaceProperty(N.prototype, 'first', f);",
        "const spy = vi.spyOn; spy(N.prototype, 'first');",
        "sinon.stub(N.prototype, `first`).returns(2);",
    ] {
        let writes = prototype_writes(src);
        assert!(!writes.dynamic, "{src}");
        assert_eq!(writes.named, vec!["first".to_string()], "{src}");
    }
    let both = prototype_writes(
        "jest.spyOn(N.prototype, 'other');\nObject.assign(N.prototype, { first });",
    );
    assert!(both.dynamic);
    assert_eq!(both.named, vec!["other".to_string()]);
}

#[test]
fn unrelated_prototype_mentions_are_not_writes() {
    for src in [
        "const s = Array.prototype.slice.call(xs);",
        "Object.prototype.hasOwnProperty.call(o, 'k');",
        "// prototype note\nconst [a, b] = x;",
        "const [a, b] = x; Object.assign({}, o); Reflect.metadata('k', v);",
        "let xs: string[] = []; arr[i] = v; Array.prototype.slice.call(xs);",
        "expect(Object.getPrototypeOf(x)).toBe(N.prototype);",
        "const o = Object.create(N.prototype, {});",
        "const d = Object.getOwnPropertyDescriptor(N.prototype, 'first');",
        "import assert from 'node:assert';\nassert.strictEqual(N.prototype, p);",
        "import * as assert from 'assert/strict';\nassert.equal(N.prototype, p);",
        "const assert = require('node:assert');\nassert.deepEqual(N.prototype, p);",
        // #18840 review: a borrowed read-only method reads its argument.
        "Object.prototype.hasOwnProperty.call(N.prototype, 'first');",
        "Object.prototype.isPrototypeOf.call(N.prototype, inst);",
        "Object.prototype.propertyIsEnumerable.apply(N.prototype, ['first']);",
    ] {
        assert_eq!(
            prototype_writes(src),
            super::PrototypeWrites::default(),
            "{src}"
        );
    }
}
