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
    ] {
        assert!(!written(src), "{src}");
    }
}
