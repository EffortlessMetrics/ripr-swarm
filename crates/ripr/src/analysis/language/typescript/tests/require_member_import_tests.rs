//! A member of a literal `require()` is a named import (#9188). `const f =
//! require("./lib").f` picks one export out of a CommonJS module, so it
//! records the import `const { f } = require("./lib")` records and a call
//! through `f` reaches the owner. A call on the member, a computed key that is
//! not a string literal and a dynamic `require` argument stay unread.

use super::*;

fn imports_of(source: &str) -> Vec<(String, Option<String>, String, bool)> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    extract_imports_from_statements(&parsed.program.body)
        .into_iter()
        .map(|import| {
            (
                import.source,
                import.imported,
                import.local,
                import.namespace,
            )
        })
        .collect()
}

fn named(source: &str, imported: &str, local: &str) -> (String, Option<String>, String, bool) {
    (
        source.to_string(),
        Some(imported.to_string()),
        local.to_string(),
        false,
    )
}

#[test]
fn member_of_a_literal_require_records_a_named_import() {
    assert_eq!(
        imports_of("const stringify = require('./lib').stringify;\n"),
        vec![named("./lib", "stringify", "stringify")]
    );
    assert_eq!(
        imports_of("var s = require('./lib').stringify;\n"),
        vec![named("./lib", "stringify", "s")],
        "a renamed local keeps the exported name"
    );
    assert_eq!(
        imports_of("const s = require('./lib')['stringify'];\n"),
        vec![named("./lib", "stringify", "s")],
        "a string-literal key is the same member"
    );
}

#[test]
fn only_a_plain_member_of_a_literal_require_is_read() {
    for source in [
        "const s = require('./lib').make();\n",
        "const s = require('./lib')[key];\n",
        "const s = require('./lib')?.stringify;\n",
        "const s = require(name).stringify;\n",
        "const s = require('./lib').a.b;\n",
        "const s = other('./lib').stringify;\n",
        "const s = require('./lib').default;\n",
        "const s = require('./lib')['default'];\n",
    ] {
        assert_eq!(imports_of(source), Vec::new(), "{source}");
    }
}

#[test]
fn destructured_and_whole_module_requires_are_unchanged() {
    assert_eq!(
        imports_of("const { stringify } = require('./lib');\n"),
        vec![named("./lib", "stringify", "stringify")]
    );
    assert_eq!(
        imports_of("const lib = require('./lib');\n"),
        vec![(
            "./lib".to_string(),
            Some("default".to_string()),
            "lib".to_string(),
            true
        )]
    );
}

const OWNER: &str = "exports.stringify = function stringify(obj, options) {\n  if (typeof options === 'undefined') {\n    return JSON.stringify(obj);\n  }\n  return JSON.stringify(obj, null, 2);\n};\n";

fn class_for(label: &str, binding: &str, call: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/lib.js"), OWNER)?;
    ts_write_file(
        &root.join("test/lib.test.js"),
        &format!(
            "{binding}\n\ntest('plain', () => {{\n  expect({call}).toBe('{{\"a\":1}}');\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/lib.js",
            &[(2, "  if (typeof options === 'undefined') {")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

#[test]
fn a_call_through_the_member_binding_reaches_the_owner() -> Result<(), String> {
    // A renamed local, so the owner's own name cannot relate the call.
    let member = class_for(
        "req-member",
        "const s = require('../src/lib').stringify;",
        "s({ a: 1 })",
    )?;
    let destructured = class_for(
        "req-destructured",
        "const { stringify: s } = require('../src/lib');",
        "s({ a: 1 })",
    )?;
    assert_eq!(member, ExposureClass::WeaklyExposed, "member form relates");
    assert_eq!(member, destructured, "same program, same reading");
    Ok(())
}

#[test]
fn a_member_of_another_module_or_another_name_does_not_reach_the_owner() -> Result<(), String> {
    let other_module = class_for(
        "req-other-module",
        "const stringify = require('../src/other').stringify;",
        "stringify({ a: 1 })",
    )?;
    assert_eq!(other_module, ExposureClass::NoStaticPath);
    let other_name = class_for(
        "req-other-name",
        "const stringify = require('../src/lib').pretty;",
        "stringify({ a: 1 })",
    )?;
    assert_eq!(other_name, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn a_file_that_binds_its_own_require_reads_no_import() {
    for source in [
        "const require = () => ({ stringify() {} });\nconst s = require('./lib').stringify;\n",
        "function require() {}\nconst { stringify } = require('./lib');\n",
        "let require = null;\nconst lib = require('./lib');\n",
    ] {
        assert_eq!(imports_of(source), Vec::new(), "{source}");
    }
    assert_eq!(
        imports_of(
            "import { createRequire } from 'node:module';\nconst require = createRequire(import.meta.url);\nconst s = require('./lib').stringify;\n"
        )
        .into_iter()
        .filter(|import| import.0 == "./lib")
        .collect::<Vec<_>>(),
        vec![named("./lib", "stringify", "s")],
        "createRequire keeps the loader identity"
    );
}

#[test]
fn a_reassigned_import_binding_does_not_reach_the_owner() -> Result<(), String> {
    for (label, binding) in [
        (
            "req-let-member",
            "let s = require('../src/lib').stringify;\ns = () => '{\"a\":1}';",
        ),
        (
            "req-let-destructured",
            "let { stringify: s } = require('../src/lib');\ns = () => '{\"a\":1}';",
        ),
        (
            "req-var-member",
            "var s = require('../src/lib').stringify;\ns = () => '{\"a\":1}';",
        ),
    ] {
        let class = class_for(label, binding, "s({ a: 1 })")?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{label}");
    }
    // The same bindings without the reassignment still relate.
    let class = class_for(
        "req-let-unwritten",
        "let s = require('../src/lib').stringify;",
        "s({ a: 1 })",
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_shadowed_require_does_not_reach_the_owner() -> Result<(), String> {
    for (label, binding) in [
        (
            "req-shadow-member",
            "const require = () => ({ stringify: () => '{\"a\":1}' });\nconst s = require('../src/lib').stringify;",
        ),
        (
            "req-shadow-destructured",
            "const require = () => ({ stringify: () => '{\"a\":1}' });\nconst { stringify: s } = require('../src/lib');",
        ),
    ] {
        let class = class_for(label, binding, "s({ a: 1 })")?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

fn ts_imports_of(source: &str) -> usize {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
    extract_imports_from_statements(&parsed.program.body).len()
}

#[test]
fn every_way_of_writing_a_mutable_require_binding_records_no_import() {
    for source in [
        "let s = require('./lib').f;\ns = other;\n",
        "var s = require('./lib').f;\ns += 1;\n",
        "let s = require('./lib').f;\ns++;\n",
        "let s = require('./lib').f;\n[s] = list;\n",
        "let s = require('./lib').f;\n({ s } = bag);\n",
        "let s = require('./lib').f;\nfor (s of list) {}\n",
        "let s = require('./lib').f;\nfunction swap() { s = other; }\n",
        "let { f: s } = require('./lib');\ns = other;\n",
        "let lib = require('./lib');\nlib = other;\n",
    ] {
        assert_eq!(imports_of(source), Vec::new(), "{source}");
    }
    assert_eq!(
        ts_imports_of("let s = require('./lib').f;\n(s as any) = other;\n"),
        0,
        "a wrapped target is still a write"
    );
}

#[test]
fn bindings_that_are_not_rewritten_keep_their_import() {
    // A `const` cannot be reassigned (a same-named parameter write is another
    // binding); a member write does not rebind the local.
    for source in [
        "const s = require('./lib').f;\nfunction t(s) { s = 1; }\n",
        "let s = require('./lib').f;\ns.prop = 1;\n",
        "let lib = require('./lib');\nlib.value = 1;\n",
        "let s = require('./lib').f;\nconsole.log(s);\n",
    ] {
        assert_eq!(imports_of(source).len(), 1, "{source}");
    }
}

#[test]
fn a_hoisted_block_require_or_a_late_create_require_import_is_read_conservatively() {
    assert_eq!(
        imports_of(
            "if (true) { function require() { return { f() {} }; } }\nconst s = require('./lib').f;\n"
        ),
        Vec::new(),
        "a block-level function require hoists in sloppy CommonJS"
    );
    assert_eq!(
        imports_of(
            "const require = createRequire(import.meta.url);\nconst s = require('./lib').f;\nimport { createRequire } from 'node:module';\n"
        )
        .into_iter()
        .filter(|import| import.0 == "./lib")
        .collect::<Vec<_>>(),
        vec![named("./lib", "f", "s")],
        "imports hoist, so their position does not matter"
    );
}

#[test]
fn a_member_picked_off_a_const_require_namespace_is_a_named_import() {
    let lib = (
        "./lib".to_string(),
        Some("default".to_string()),
        "lib".to_string(),
        true,
    );
    assert_eq!(
        imports_of("const lib = require('./lib');\nconst s = lib.stringify;\n"),
        vec![lib.clone(), named("./lib", "stringify", "s")]
    );
    assert_eq!(
        imports_of("const lib = require('./lib');\nconst s = lib['stringify'];\n"),
        vec![lib.clone(), named("./lib", "stringify", "s")]
    );
    assert_eq!(
        imports_of("const lib = require('./lib');\nconst { stringify, pretty: p } = lib;\n"),
        vec![
            lib.clone(),
            named("./lib", "stringify", "stringify"),
            named("./lib", "pretty", "p")
        ]
    );
}

#[test]
fn only_a_plain_member_of_a_const_namespace_is_read() {
    for source in [
        // A mutable or rewritten namespace may no longer be the module.
        "let lib = require('./lib');\nconst s = lib.stringify;\n",
        "var lib = require('./lib');\nconst s = lib.stringify;\n",
        // Not declared before use, not a namespace, a call, an optional or deeper member.
        "const s = lib.stringify;\nconst lib = require('./lib');\n",
        "const lib = other('./lib');\nconst s = lib.stringify;\n",
        "const lib = require('./lib');\nconst s = lib.make();\n",
        "const lib = require('./lib');\nconst s = lib?.stringify;\n",
        "const lib = require('./lib');\nconst s = lib.a.b;\n",
        "const lib = require('./lib');\nconst s = lib.default;\n",
        // An alias of the namespace is not followed.
        "const lib = require('./lib');\nconst again = lib;\nconst s = again.stringify;\n",
    ] {
        let imports = imports_of(source);
        assert!(
            !imports
                .iter()
                .any(|import| !import.3 && import.0 == "./lib"),
            "{source}: {imports:?}"
        );
    }
}

#[test]
fn a_call_through_a_namespace_member_alias_reaches_the_owner() -> Result<(), String> {
    let alias = class_for(
        "req-ns-alias",
        "const lib = require('../src/lib');\nconst s = lib.stringify;",
        "s({ a: 1 })",
    )?;
    let destructured = class_for(
        "req-ns-destructured",
        "const { stringify: s } = require('../src/lib');",
        "s({ a: 1 })",
    )?;
    assert_eq!(alias, ExposureClass::WeaklyExposed);
    assert_eq!(alias, destructured, "same program, same reading");
    let other = class_for(
        "req-ns-other-name",
        "const lib = require('../src/lib');\nconst s = lib.pretty;",
        "s({ a: 1 })",
    )?;
    assert_eq!(other, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn destructuring_records_the_bound_local_or_nothing() {
    let lib = (
        "./lib".to_string(),
        Some("default".to_string()),
        "lib".to_string(),
        true,
    );
    // A default keeps the plain local, direct or through a namespace.
    assert_eq!(
        imports_of("const { f: g = 1 } = require('./lib');\n"),
        vec![named("./lib", "f", "g")]
    );
    assert_eq!(
        imports_of("const { f = 1 } = require('./lib');\n"),
        vec![named("./lib", "f", "f")]
    );
    assert_eq!(
        imports_of("const lib = require('./lib');\nconst { f: g = 1 } = lib;\n"),
        vec![lib, named("./lib", "f", "g")]
    );
    // A nested pattern binds other names, so no import is recorded for it.
    for source in [
        "const { a: { b } } = require('./lib');\n",
        "const { a: [b] } = require('./lib');\n",
        "const { a: { b } = {} } = require('./lib');\n",
    ] {
        assert_eq!(imports_of(source), Vec::new(), "{source}");
    }
}

#[test]
fn a_rewritten_member_alias_of_a_namespace_records_no_import() {
    for source in [
        "const lib = require('./lib');\nlet s = lib.f;\ns = other;\n",
        "const lib = require('./lib');\nlet { f: s } = lib;\ns = other;\n",
    ] {
        assert!(
            !imports_of(source)
                .iter()
                .any(|import| !import.3 && import.0 == "./lib"),
            "{source}"
        );
    }
}

#[test]
fn a_namespace_whose_members_are_replaced_yields_no_member_import() {
    // `lib.f = stub` makes the later `lib.f` the stub, not the module's
    // export (#10464 review).
    for source in [
        "const lib = require('./lib');\nlib.f = () => 1;\nconst s = lib.f;\n",
        "const lib = require('./lib');\nlib['f'] = () => 1;\nconst { f: s } = lib;\n",
        "const lib = require('./lib');\ndelete lib.f;\nconst s = lib.f;\n",
        "const lib = require('./lib');\nObject.assign(lib, stubs);\nconst s = lib.f;\n",
        "const lib = require('./lib');\nObject.defineProperty(lib, 'f', desc);\nconst s = lib.f;\n",
    ] {
        assert!(
            !imports_of(source)
                .iter()
                .any(|import| !import.3 && import.0 == "./lib"),
            "{source}"
        );
    }
    // Passing a member value, or reading, does not replace anything.
    assert!(
        imports_of("const lib = require('./lib');\nuse(lib.g);\nconst s = lib.f;\n")
            .iter()
            .any(|import| !import.3 && import.0 == "./lib" && import.1.as_deref() == Some("f")),
    );
}

#[test]
fn an_escaping_namespace_yields_no_member_import() {
    // An alias, wrapper or argument can reach the namespace's members even
    // though `lib` itself is never assigned through (#10464 review).
    for source in [
        "const lib = require('./lib');\nconst alias = lib;\nalias.f = () => 1;\nconst s = lib.f;\n",
        "const lib = require('./lib');\nconst box = { lib };\nbox.lib.f = () => 1;\nconst s = lib.f;\n",
        "const lib = require('./lib');\nmutate([lib]);\nconst s = lib.f;\n",
        "const lib = require('./lib');\ndelete lib?.f;\nconst s = lib.f;\n",
    ] {
        assert!(
            !imports_of(source)
                .iter()
                .any(|import| !import.3 && import.0 == "./lib"),
            "{source}"
        );
    }
}

/// The member imports (not the namespace binding itself) a TypeScript source
/// records, after checking the fixture parses cleanly into its three
/// statements, so a syntax slip cannot make a negative pass on nothing.
fn ts_member_imports(source: &str) -> Vec<(String, Option<String>, String, bool)> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
    assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
    assert_eq!(parsed.program.body.len(), 3, "{source}");
    extract_imports_from_statements(&parsed.program.body)
        .into_iter()
        .map(|import| {
            (
                import.source,
                import.imported,
                import.local,
                import.namespace,
            )
        })
        .filter(|import| !import.3)
        .collect()
}

#[test]
fn a_typescript_wrapped_member_write_taints_the_namespace() {
    let control = ts_member_imports("const lib = require('./lib');\nstub();\nconst s = lib.f;\n");
    assert_eq!(control, vec![named("./lib", "f", "s")], "positive control");
    for source in [
        "const lib = require('./lib');\n(lib.f as any) = stub;\nconst s = lib.f;\n",
        "const lib = require('./lib');\n(lib.f)! = stub;\nconst s = lib.f;\n",
        "const lib = require('./lib');\n(lib.f satisfies object) = stub;\nconst s = lib.f;\n",
        "const lib = require('./lib');\n<any>lib.f = stub;\nconst s = lib.f;\n",
    ] {
        assert_eq!(ts_member_imports(source), Vec::new(), "{source}");
    }
}

#[test]
fn a_call_through_a_namespace_member_taints_the_namespace() {
    // `this` inside the callee is the namespace, so the call can replace its
    // exports; static, computed and optional spellings all count.
    for source in [
        "const lib = require('./lib');\nlib.__defineGetter__('f', () => stub);\nconst s = lib.f;\n",
        "const lib = require('./lib');\nlib['__defineGetter__']('f', () => stub);\nconst s = lib.f;\n",
        "const lib = require('./lib');\nlib?.install();\nconst s = lib.f;\n",
        "const lib = require('./lib');\nlib.install();\nconst { f: s } = lib;\n",
    ] {
        assert!(
            !imports_of(source)
                .iter()
                .any(|import| !import.3 && import.0 == "./lib"),
            "{source}"
        );
    }
    // Passing a member value to a free function is a passive read.
    assert!(
        imports_of("const lib = require('./lib');\nuse(lib.g);\nconst s = lib.f;\n")
            .iter()
            .any(|import| !import.3 && import.1.as_deref() == Some("f")),
    );
}

#[test]
fn a_tagged_template_through_a_namespace_member_taints_the_namespace() {
    // A member tag is invoked with the namespace as `this`, like a call.
    for source in [
        "const lib = require('./lib');\nlib.install`replace`;\nconst s = lib.f;\n",
        "const lib = require('./lib');\nlib['install']`replace`;\nconst s = lib.f;\n",
        "const lib = require('./lib');\nlib.install`replace`;\nconst { f: s } = lib;\n",
    ] {
        assert!(
            !imports_of(source)
                .iter()
                .any(|import| !import.3 && import.0 == "./lib"),
            "{source}"
        );
    }
    // A free-function tag over a member value is a passive read.
    assert!(
        imports_of("const lib = require('./lib');\ntag`x${lib.g}`;\nconst s = lib.f;\n")
            .iter()
            .any(|import| !import.3 && import.1.as_deref() == Some("f")),
    );
}

#[test]
fn a_replaced_export_through_a_tagged_receiver_is_not_credited() -> Result<(), String> {
    for (name, setup) in [
        ("static", "lib.install`replace`;"),
        ("computed", "lib['install']`replace`;"),
    ] {
        let class = class_for(
            &format!("ns-receiver-tag-{name}"),
            &format!("const lib = require('../src/lib');\n{setup}\nconst s = lib.stringify;"),
            "s({ a: 1 })",
        )?;
        // The code of the test leads to the export (#21293): no gap is
        // claimed, and no credit is given.
        assert_eq!(class, ExposureClass::StaticUnknown, "{name}");
    }
    Ok(())
}

#[test]
fn a_replaced_export_through_a_receiver_call_is_not_credited() -> Result<(), String> {
    let class = class_for(
        "ns-receiver-call",
        "const lib = require('../src/lib');\nlib.__defineGetter__('stringify', () => () => '{\"a\":1}');\nconst s = lib.stringify;",
        "s({ a: 1 })",
    )?;
    assert_eq!(class, ExposureClass::StaticUnknown);
    Ok(())
}

/// #10600: both readers see the same source. Registration may narrow a real
/// import to one active, call-only binding, but cannot invent its identity.
#[test]
fn namespace_pick_identity_is_shared_with_registration_admission() {
    for (setup, member, imported, admitted) in [
        (
            "const runner = require('node:test'); const register = runner.test;",
            "test",
            true,
            true,
        ),
        (
            "const runner = require('node:test'), { it: register } = runner;",
            "it",
            true,
            true,
        ),
        (
            "import runner = require('node:test'); const register = runner.test;",
            "test",
            true,
            true,
        ),
        (
            "let runner = require('node:test'); const register = runner.test;",
            "test",
            false,
            false,
        ),
        (
            "const register = runner.test; const runner = require('node:test');",
            "test",
            false,
            false,
        ),
        (
            "const runner = require('node:test'); const register = runner.test; delete runner.test;",
            "test",
            false,
            false,
        ),
        (
            "const runner = require('node:test'); const register = runner.test; Object.assign(runner, {});",
            "test",
            false,
            false,
        ),
        (
            "const runner = require('node:test'); const register = runner.test; runner.test`x`;",
            "test",
            false,
            false,
        ),
        (
            "const runner = require('node:test'); const register = runner.default;",
            "default",
            false,
            false,
        ),
        (
            "const runner = require('node:test'); const register = runner.xit;",
            "xit",
            true,
            false,
        ),
        (
            "const runner = require('node:test'); const register = runner.test; consume(register);",
            "test",
            true,
            false,
        ),
        (
            "const runner = require('node:test'); const register = runner['test'];",
            "test",
            true,
            false,
        ),
        (
            "const runner = require('node:test'), register = runner['test'];",
            "test",
            true,
            false,
        ),
        (
            "const runner = require('node:test'); const { test: register = fake } = runner;",
            "test",
            true,
            false,
        ),
    ] {
        let source = format!("{setup}\nregister('example', () => {{}});");
        let file = Path::new("runner.test.ts");
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}");
        let imports = extract_imports_for_test_file(&parsed.program.body);
        let found = imports.iter().any(|import| {
            import.source == "node:test"
                && import.imported.as_deref() == Some(member)
                && import.local == "register"
                && !import.namespace
        });
        assert_eq!(found, imported, "import identity: {source}");
        let registrations = admission::namespace_pick_locals_for_test(&source, file);
        assert_eq!(
            registrations.iter().any(|name| name == "register"),
            admitted,
            "registration: {source}"
        );
    }
}
