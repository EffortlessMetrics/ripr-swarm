//! Entry forms recorded for a test file that replaces a function on its
//! module object (#15939). The relation and rendered-finding proofs run the
//! built binary in `crates/ripr/tests/typescript_replaced_owner_function.rs`.

use super::super::TypeScriptImport;
use super::super::function_replacement::replaced_function_member_names;

#[test]
fn replacement_names_record_the_documented_entry_forms() {
    let names = |source: &str| replaced_function_member_names(source, &[]);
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
fn a_replace_bound_by_a_relative_import_is_not_a_stubbing_call() {
    // #20570: radash calls its own `_.replace(list, item, match)`.
    let import = |local: &str, source: &str, namespace: bool| TypeScriptImport {
        source: source.to_string(),
        imported: (!namespace).then(|| local.to_string()),
        local: local.to_string(),
        namespace,
    };
    let own = [
        import("_", "..", true),
        import("replace", "../array", false),
    ];
    let names = |source: &str| replaced_function_member_names(source, &own);
    let nothing: [&str; 0] = [];
    assert_eq!(names("_.replace(['a'], undefined, () => true);"), nothing);
    assert_eq!(names("_.replace(list, item, match);"), nothing);
    assert_eq!(names("replace(list, item, match);"), nothing);
    // A member named by a string literal is still recorded: a sandbox that
    // a test helper exports reaches `replace` the same way.
    assert_eq!(names("_.replace(ns, 'run', fake);"), ["ns.run"]);
    assert_eq!(names("replace(load(), 'run', fake);"), ["run"]);
    // Another receiver, a call result and an optional chain stay unknown.
    assert_eq!(names("sinon.replace(_, 'run', fake);"), ["_.run"]);
    assert_eq!(names("box().replace(['a'], undefined, fake);"), ["*"]);
    assert_eq!(names("_?.replace(list, item, match);"), ["list.*"]);
    // Only `replace` is read this way: a stub through the same local records.
    assert_eq!(names("_.stub(ns, 'run');"), ["ns.run"]);
    // A package import is not project code.
    let package = [
        import("_", "lodash", true),
        import("replace", "sinon", false),
    ];
    let names = |source: &str| replaced_function_member_names(source, &package);
    assert_eq!(names("_.replace(ns, 'run', fake);"), ["ns.run"]);
    assert_eq!(names("replace(ns, 'run', fake);"), ["ns.run"]);
}

#[test]
fn object_assign_and_module_table_writes_are_replacements() {
    // #17990.
    let names = |source: &str| replaced_function_member_names(source, &[]);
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
