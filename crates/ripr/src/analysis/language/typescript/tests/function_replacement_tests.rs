//! Entry forms recorded for a test file that replaces a function on its
//! module object (#15939). The relation and rendered-finding proofs run the
//! built binary in `crates/ripr/tests/typescript_replaced_owner_function.rs`.

/// The entries of a CommonJS test file.
fn replaced_function_member_names(source: &str) -> Vec<String> {
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, source, oxc_span::SourceType::ts()).parse();
    super::super::function_replacement::replaced_function_member_names(source, &parsed.program)
}

#[test]
fn replacement_names_record_the_documented_entry_forms() {
    let names = replaced_function_member_names;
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
        "_.replace('Hi Fred', key, fn);",
        "_.stub({ a: 1, 'b': [true, null, 'two words'] });",
        "_.replace(12, key, fn);",
    ] {
        assert_eq!(names(call), nothing, "{call}");
    }
    assert_eq!(names("sinon.replace([ns][0], key, fake);"), ["*"]);
    // #21857: a helper may load the module a string names, or write the
    // module a literal holds.
    for call in [
        "stub('../src/m', { run: fake });",
        "h.replace('../src/m', key, fake);",
        "h.stub({ mod: ns, run: fake });",
        "h.stub({ ns });",
        "h.stub({ path: '../src/m' });",
        "stub([ns], key, fake);",
        "stub(`../src/${name}`, fake);",
    ] {
        assert_eq!(names(call), ["*"], "{call}");
    }
    assert_eq!(names("h.replace('../src/m', 'run', fake);"), ["run"]);
    assert_eq!(names("mock.method('../src/m', 'run', fake);"), ["run"]);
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
fn module_table_entries_carry_the_readable_key() {
    // #21706.
    let names = replaced_function_member_names;
    assert_eq!(
        names("require.cache['unrelated-fake-key'] = stub;"),
        ["!table:unrelated-fake-key"]
    );
    assert_eq!(
        names("require.cache['../lib/calc.js'] = stub;"),
        ["!table:calc"]
    );
    assert_eq!(
        names("require.cache['./a.test'] = stub;"),
        ["!table:a,test"]
    );
    assert_eq!(
        names("const fake = 'plugin-name'; require.cache[fake] = stub;"),
        ["!table:plugin-name"]
    );
    assert_eq!(names("require.cache['./Calc.JS'] = stub;"), ["!table:Calc"]);
    for source in [
        "require.cache[other] = stub;",
        "require.cache['/abs/x.js'] = stub;",
        concat!("require.cache['C:", "/x.js'] = stub;"),
        "require.cache['a' + b] = stub;",
        "require.cache[`${a}`] = stub;",
        "require.cache[keys[0]] = stub;",
        "Module._findPath = f; require.cache['x'] = stub;",
        "Module.registerHooks(h); require.cache['x'] = stub;",
        r"require.cache['lib\\calc'] = stub;",
        r"require.cache['\\\\server\\share\\calc'] = stub;",
        "require.cache['x'] = stub; require.cache[require.resolve('../lib/calc')] = stub;",
    ] {
        assert!(names(source).contains(&"!table:*".to_string()), "{source}");
    }
}

#[test]
fn a_replace_over_an_array_literal_is_not_a_stubbing_call() {
    // #20570: radash calls its own `_.replace(list, item, match)`.
    let names = replaced_function_member_names;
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
    assert_eq!(names("_.stub([1], key);"), nothing);
    assert_eq!(names("_.stub([m], key);"), ["*"]);
    assert_eq!(names("_.stub([m][0], key);"), ["*"]);
}

#[test]
fn object_assign_and_module_table_writes_are_replacements() {
    // #17990.
    let names = replaced_function_member_names;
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
        ["!table:*"]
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

#[test]
fn a_fresh_object_target_replaces_nothing() {
    // #21857.
    let names = replaced_function_member_names;
    let nothing: [&str; 0] = [];
    for call in [
        "Object.defineProperty({}, k, { value: 1 });",
        "Object.defineProperty({ a: 1 }, k, { value: 1 });",
        "Object.defineProperty(({}), k, { value: 1 });",
        "Reflect.defineProperty([], k, { value: 1 });",
        "Object.defineProperty({ a: ns }, k, { value: 1 });",
        "Object.assign({}, { run: 1 }, ns);",
        "Object.assign(({}), ns);",
    ] {
        assert_eq!(names(call), nothing, "{call}");
    }
    // A target that may hold the module keeps its entry.
    for call in [
        "Object.defineProperty({ ns }.ns, k, d);",
        "Object.defineProperty(({}, ns), k, d);",
        "Object.defineProperty({} && ns, k, d);",
        "Object.defineProperty(require('../src/m'), k, d);",
    ] {
        assert_eq!(names(call), ["*"], "{call}");
    }
    assert_eq!(
        names("Object.assign(require('../src/m'), { run: fake });"),
        ["require(,,/src/m).run"]
    );
    assert_eq!(
        names("Object.assign(require('../src/m'), fakes);"),
        ["require(,,/src/m).*"]
    );
}

#[test]
fn writes_through_an_index_or_another_name_reach_the_import() {
    // #21857.
    let names = replaced_function_member_names;
    let nothing: [&str; 0] = [];
    for source in [
        "ns[k] = fake;",
        "ns[keys[0]] = fake;",
        "ns[k] /* swap */ = fake;",
        "ns[\n  k\n] &&= fake;",
        "(ns as any)[k] = fake;",
        "before(() => { return ns[k] = fake; });",
        "let z = 0;\nz = 1, ns[k] = fake;",
        "[ns[k]] = [fake];",
        "({ f: ns[k] } = { f: fake });",
    ] {
        assert_eq!(names(source), ["ns.[]"], "{source}");
    }
    assert_eq!(names("ns['run'] = fake;"), ["ns.run"]);
    assert_eq!(names("ns[`run`] = fake;"), ["ns.run"]);
    for source in [
        "process.env[k] = 'x';",
        "ns.store[k] = 1;",
        "ns[0] = 1;",
        "const v = ns[k];",
        "const rows: Row[] = [];",
        "const size: Props['size'] = 1;",
        "if (ns[k] === fake) {}",
        // Text, not code.
        "const text = `\nns[k] = 1;\n`;",
        "/* sample:\nns[k] = 1;\n*/",
        // The function's own `ns`.
        "function f(ns) { ns[k] = 1; }",
    ] {
        assert_eq!(names(source), nothing, "{source}");
    }
    let run = |source: &str| names(source).contains(&"ns.run".to_string());
    for source in [
        "const o = ns;\no.run = fake;",
        "const o = ns || {};\no.run = fake;",
        "let o;\no = ns;\no.run = fake;",
        "const a = ns;\nconst b = a;\nconst c = b;\nconst d = c;\nconst e = d;\ne.run = fake;",
        "function put(o = ns) { o.run = fake; }\nput();",
        "function put(o) { o.run = fake; }\nfunction outer(p) { put(p); }\nouter(ns);",
        "const put = (o) => { o.run = fake; };\nput(ns);",
        "const put = o => o.run = fake;\nput(ns);",
        "const put = function (o) { o.run = fake; };\nput(ns);",
        "const h = { put(o) { o.run = fake; } };\nh.put(ns);",
        "const h = { put: (o) => { o.run = fake; } };\nh.put(ns);",
        "class H { static put(o) { o.run = fake; } }\nH.put(ns);",
        "function put(o) { sinon.stub(o, 'run'); }\nput(ns);",
    ] {
        assert!(run(source), "{source}");
    }
    assert_eq!(
        names("function put(o, k) { Object.defineProperty(o, k, d); }\nput(ns, 'run');"),
        ["ns.[]", "o.*"]
    );
    assert_eq!(
        names("function put(o) { o.run = fake; }\nput(require('../src/m'));"),
        ["o.run", "require(,,/src/m).run"]
    );
    // A fresh local, a fresh argument, a call result, a value the module
    // holds and another function's `o` name no import.
    for source in [
        "const o = {};\no.run = fake;",
        "function put(o) { o.run = fake; }\nput({});",
        "function put(o) { o.run = fake; }\nput(ns.store);",
        "const o = ns\n  .make();\no.run = 1;",
        "function f() { const o = ns; return o.read(); }\nfunction g() { const o = {}; o.run = 1; }",
        "function put(o) { o.run = 1; }\nfunction show(o) { return o; }\nshow(ns); put({});",
    ] {
        assert!(!run(source), "{source}");
    }
}

#[test]
fn many_carried_writes_fall_back_to_an_unread_name() {
    // #21857: the work stays bounded for a generated file.
    let mut source = String::new();
    for index in 0..300 {
        source.push_str(&format!("o = ns{index};\no.k{index} = 1;\n"));
    }
    let names = replaced_function_member_names(&source);
    assert!(names.contains(&"ns299.[]".to_string()));
    assert!(names.len() < 30_000, "{}", names.len());
}
