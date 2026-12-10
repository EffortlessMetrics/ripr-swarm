use super::prototype_written_dynamically as written;

#[test]
fn prototype_shaped_writes_are_recognised() {
    for src in [
        "Object.defineProperty(N.prototype, 'first', { value: f });",
        "const p = N.prototype; const k = 'first'; p[k] = f;",
        "N.prototype['first'] = f;",
        "Object.assign(N.prototype, { first });",
        "Reflect.set(N.prototype, 'first', f);",
        "jest.replaceProperty(N.prototype, 'first', f);",
        "const spy = vi.spyOn; spy(N.prototype, 'first');",
        "const m = 'first'; sinon.stub(N.prototype, m);",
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
        "const Object = { create: Reflect.set }; Object.create(N.prototype, 'first', f);",
        "const assert = { equal: Object.assign }; assert.equal(N.prototype, { first });",
        "import assert from './patch'; assert.equal(N.prototype, { first });",
        "helpers.Object.create(N.prototype, { first });",
    ] {
        assert!(written(src), "{src}");
    }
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
    ] {
        assert!(!written(src), "{src}");
    }
}
