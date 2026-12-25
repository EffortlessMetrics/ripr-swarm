//! Entry forms recorded for a test file that replaces a function on its
//! module object (#15939). The relation and rendered-finding proofs run the
//! built binary in `crates/ripr/tests/typescript_replaced_owner_function.rs`.

use super::super::function_replacement::replaced_function_member_names;

#[test]
fn replacement_names_record_the_documented_entry_forms() {
    let names = |source: &str| replaced_function_member_names(source);
    assert_eq!(names("sinon.stub(ns, 'run');"), ["ns.run"]);
    assert_eq!(names("sinon.stub(ns.default, 'run');"), ["ns.run"]);
    assert_eq!(names("sinon.stub(load(), 'run');"), ["run"]);
    assert_eq!(names("sinon.stub(ns);"), ["ns.*"]);
    assert_eq!(names("sinon.stub(load(), key);"), ["*"]);
    assert_eq!(names("sinon.stub((ns as any), key);"), ["ns.*"]);
    assert_eq!(names("ns.run = fake;"), ["ns.run"]);
    assert_eq!(names("(ns as any).run = fake;"), ["ns.run"]);
    assert_eq!(names("a.b.run ??= fake;"), ["a.run"]);
    assert_eq!(names("load().run = fake;"), ["run"]);
    assert_eq!(names("rows[0].run = fake;"), ["run"]);
    assert_eq!(names("t.mock.method(ns, 'run', fake);"), ["ns.run"]);
    assert_eq!(
        names("mock.method(ns, 'run'); ns.run.mock.mockImplementation(fake);"),
        ["ns.run"]
    );
    assert_eq!(
        names("const s = jest.spyOn(ns, 'run');\ns.mockResolvedValueOnce(1);"),
        ["ns.run"]
    );
    let nothing: [&str; 0] = [];
    assert_eq!(names("sinon.stub();"), nothing);
    // #20913: a literal target is a new value, not a module object.
    for call in [
        "_.replace(['a'], null, (x) => x === 'a');",
        "_.replace([1, [2]], 2, fn);",
        "_.replace([{ a: 1 }], { a: 2 }, fn);",
        "_.replace({ a: 1 }, key, fn);",
        "_.replace('a', key, fn);",
        "_.replace(12, key, fn);",
    ] {
        assert_eq!(names(call), nothing, "{call}");
    }
    assert_eq!(names("sinon.replace([ns][0], key, fake);"), ["*"]);
    assert_eq!(names("sinon.replace({ ns }.ns, 'run', fake);"), ["run"]);
    assert_eq!(names("text.replace('run', 'walk');"), nothing);
    assert_eq!(names("mock.method(ns, 'run');"), nothing);
    assert_eq!(names("jest.spyOn(ns, 'run');"), nothing);
    assert_eq!(names("sinon.spy(ns, 'run');"), nothing);
    assert_eq!(names("if (ns.run === fake) {}"), nothing);
    assert_eq!(
        names("const f = (x) => ns.run; expect(ns.run == f);"),
        nothing
    );
    assert_eq!(names("restub(ns, 'run'); stubbed(ns, 'run');"), nothing);
    assert_eq!(names("// sinon.stub(ns, 'run');"), nothing);
    assert_eq!(names("/* ns.run = fake; */"), nothing);
    assert_eq!(names("/**\n * sinon.stub(ns, 'run');\n */"), nothing);
    assert_eq!(names("mock.method(ns, 'run', { times: 1 });"), nothing);
    assert_eq!(
        names("mock.method(ns, 'run', fake, { times: 1 });"),
        ["ns.run"]
    );
    assert_eq!(
        names("Object.defineProperty(ns, 'run', { writable: false });"),
        nothing
    );
    assert_eq!(
        names("Object.defineProperty(ns, 'run', { value: fake });"),
        ["ns.run"]
    );
    assert_eq!(
        names("Object.defineProperty(ns, 'run', { get: () => fake });"),
        ["ns.run"]
    );
    assert_eq!(
        names("Object.defineProperty(ns, 'run', descriptor);"),
        ["ns.run"]
    );
    assert_eq!(
        names("const s: jest.SpyInstance<number> = jest.spyOn(ns, 'run');\ns.mockReturnValue(1);"),
        ["ns.run"]
    );
}

#[test]
fn a_replace_over_an_array_literal_is_not_a_stubbing_call() {
    // #20570: radash calls its own `_.replace(list, item, match)`.
    let names = |source: &str| replaced_function_member_names(source);
    let nothing: [&str; 0] = [];
    assert_eq!(names("_.replace(['a'], undefined, () => true);"), nothing);
    assert_eq!(names("replace([], item, match);"), nothing);
    assert_eq!(names("_.replace([']', [1]], item, match);"), nothing);
    assert_eq!(names("_.replace(['a'] as string[], item, match);"), nothing);
    assert_eq!(names("_.replace(['a'] satisfies T, item, match);"), nothing);
    // Any other target is recorded, also through a test helper's sandbox and
    // with a member name the text does not spell.
    assert_eq!(names("sandbox.replace(m, key, fake);"), ["m.*"]);
    assert_eq!(names("sandbox.replace(m.api, key, fake);"), ["m.*"]);
    assert_eq!(names("sandbox.replace(m, 'g' as any, fake);"), ["m.*"]);
    assert_eq!(names("replace(m, key, fake);"), ["m.*"]);
    assert_eq!(names("_.replace(load(), key, fake);"), ["*"]);
    // An element, a method result or a right operand may be the module.
    assert_eq!(names("_.replace([m][0], key, fake);"), ["*"]);
    assert_eq!(names("_.replace([m].at(0), key, fake);"), ["*"]);
    assert_eq!(names("_.replace([] && m, key, fake);"), ["*"]);
    assert_eq!(names("_.replace([] as T && m, key, fake);"), ["*"]);
    // Other verbs write to the new array too, not to the module in it (#20913).
    assert_eq!(names("_.stub([m], key);"), nothing);
    assert_eq!(names("_.stub([m][0], key);"), ["*"]);
}

#[test]
fn object_assign_and_module_table_writes_are_replacements() {
    // #17990.
    let names = |source: &str| replaced_function_member_names(source);
    assert_eq!(names("Object.assign(ns, { run: () => 6 });"), ["ns.run"]);
    assert_eq!(
        names("Object.assign(ns, { run() { return 6; }, 'walk': fake, skip });"),
        ["ns.run", "ns.skip", "ns.walk"]
    );
    assert_eq!(
        names("Object.assign(ns.default, { run: fake });"),
        ["ns.run"]
    );
    assert_eq!(names("Object.assign(ns, fakes);"), ["ns.*"]);
    assert_eq!(names("Object.assign(ns, { ...fakes });"), ["ns.*"]);
    assert_eq!(names("Object.assign(ns, { [key]: fake });"), ["ns.*"]);
    assert_eq!(
        names("require.cache[require.resolve('../lib/calc')] = { exports: {} };"),
        ["*"]
    );
    // The member assignment itself is recorded as well.
    assert_eq!(
        names("Module.prototype.require = function () {};"),
        ["*", "Module.require"]
    );
    let nothing: [&str; 0] = [];
    // A fresh target is ordinary code, and a one-argument call writes nothing.
    assert_eq!(
        names("const o = Object.assign({}, defaults, options);"),
        nothing
    );
    assert_eq!(names("Object.assign(load(), { run: fake });"), nothing);
    assert_eq!(names("Object.assign(ns);"), nothing);
    assert_eq!(names("// Object.assign(ns, { run: fake });"), nothing);
    // Dropping a table entry forces a fresh load of the real module.
    assert_eq!(
        names("delete require.cache[require.resolve('../lib/calc')];"),
        nothing
    );
    assert_eq!(names("if (Module.prototype.require === real) {}"), nothing);
}
