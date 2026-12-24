//! Issue #10925: the per-body shadow index answers every name from one pass
//! over the body. It must reproduce the per-identifier scan exactly for every
//! shape, build once per body per run, and never outlive the run.

use super::related_tests::{
    DirectoryModuleCacheScope, local_identifier_declared_in_test_body,
    local_identifier_declared_in_test_body_scanned,
};
use super::shadow_index::{BodyShadowIndex, SHADOW_INDEX_BUILDS};
use std::collections::BTreeSet;

fn relation_guard_test(imports: &str, body: &str) -> Result<super::TypeScriptTest, String> {
    let source = format!(
        "import {{ it }} from 'vitest';\n{imports}\nit('relation guard', () => {{\n{body}\n}});\n"
    );
    let tests = super::extract_tests(std::path::Path::new("tests/pricing.test.ts"), &source);
    if tests.len() != 1 {
        return Err(format!("expected one extracted test, got {}", tests.len()));
    }
    tests
        .into_iter()
        .next()
        .ok_or_else(|| "test missing".to_string())
}

#[test]
fn relation_guard_unrelated_imports_do_not_build_shadow_indexes() -> Result<(), String> {
    let owner = super::test_owner("price", "src/pricing.ts");
    for (imports, body) in [
        (
            "import * as pricing from '../src/pricing';",
            "expect(pricing.other(1)).toBe(1);",
        ),
        ("import { expect } from 'vitest';", "expect(1).toBe(1);"),
    ] {
        let test = relation_guard_test(imports, body)?;
        let _run = DirectoryModuleCacheScope::open();
        let before = index_builds();
        assert_eq!(
            super::owner_call_relation(&test, &owner, &super::ReExportIndex::empty(), None, None),
            None,
            "an unrelated call cannot reach price"
        );
        assert_eq!(
            index_builds() - before,
            0,
            "an unrelated namespace member or runner import must not request binding facts"
        );
    }
    Ok(())
}

#[test]
fn relation_guard_namespace_calls_still_check_body_and_scope_shadows() -> Result<(), String> {
    let owner = super::test_owner("price", "src/pricing.ts");
    for (body, expected) in [
        ("expect(pricing.price(100)).toBe(100);", true),
        ("expect(pricing?.price(100)).toBe(100);", true),
        (
            "const pricing = { price: () => 100 };\nexpect(pricing.price(100)).toBe(100);",
            false,
        ),
    ] {
        let test = relation_guard_test("import * as pricing from '../src/pricing';", body)?;
        let _run = DirectoryModuleCacheScope::open();
        assert_eq!(
            super::owner_call_relation(&test, &owner, &super::ReExportIndex::empty(), None, None)
                .is_some(),
            expected,
            "{body}"
        );
    }
    let mut test = relation_guard_test(
        "import * as pricing from '../src/pricing';",
        "expect(pricing.price(100)).toBe(100);",
    )?;
    test.scope_bindings = vec![super::TypeScriptScopeBinding {
        name: "pricing".to_owned(),
        constructed_by: None,
        namespace_member_of: Vec::new(),
        file_level: false,
        parameter_end: None,
    }]
    .into();
    assert_eq!(
        super::owner_call_relation(&test, &owner, &super::ReExportIndex::empty(), None, None),
        None,
        "an enclosing binding still defeats the namespace call"
    );
    Ok(())
}

#[test]
fn relation_guard_reexports_still_check_local_and_enclosing_shadows() -> Result<(), String> {
    let root = super::ts_unique_tempdir("relation-guard-reexport")?;
    let owner_source = "export function price(value: number) { return value; }\n";
    let barrel_source = "export { price as cost } from './pricing';\n";
    super::ts_write_file(&root.join("src/pricing.ts"), owner_source)?;
    super::ts_write_file(&root.join("src/index.ts"), barrel_source)?;
    let sources = std::collections::HashMap::from([
        (
            std::path::PathBuf::from("src/pricing.ts"),
            owner_source.to_string(),
        ),
        (
            std::path::PathBuf::from("src/index.ts"),
            barrel_source.to_string(),
        ),
    ]);
    let files: Vec<_> = sources.keys().cloned().collect();
    let index = super::ReExportIndex::build(&files, &sources, &root, None, |_| false);
    let owner = super::test_owner("price", "src/pricing.ts");
    for (body, expected) in [
        ("expect(cost(100)).toBe(100);", true),
        (
            "const cost = () => 100;\nexpect(cost(100)).toBe(100);",
            false,
        ),
    ] {
        let test = relation_guard_test("import { cost } from '../src/index';", body)?;
        let _run = DirectoryModuleCacheScope::open();
        assert_eq!(
            super::owner_call_relation(&test, &owner, &index, None, Some(&root)).is_some(),
            expected,
            "{body}"
        );
    }
    let mut test = relation_guard_test(
        "import { cost } from '../src/index';",
        "expect(cost(100)).toBe(100);",
    )?;
    test.scope_bindings = vec![super::TypeScriptScopeBinding {
        name: "cost".to_owned(),
        constructed_by: None,
        namespace_member_of: Vec::new(),
        file_level: false,
        parameter_end: None,
    }]
    .into();
    assert_eq!(
        super::owner_call_relation(&test, &owner, &index, None, Some(&root)),
        None,
        "an enclosing binding still defeats the re-export call"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

fn index_builds() -> usize {
    SHADOW_INDEX_BUILDS.with(std::cell::Cell::get)
}

/// Bodies that between them hold every shape the per-identifier path models.
const BODIES: &[&str] = &[
    // Top-level declarators, later use, member access, object key.
    "it('a', () => {\n  const total = add(1, 2);\n  const o = { total: 1 };\n  x.total;\n  expect(total).toBe(3);\n});",
    // Nested-block declaration shadows only inside its block; outer use free.
    "it('b', () => {\n  if (ok) {\n    const owner = 1;\n    use(owner);\n  }\n  owner(2);\n});",
    // Use before declaration in the same block (TDZ) and hoisted function.
    "it('c', () => {\n  {\n    run(late);\n    let late = 1;\n    hoisted();\n    function hoisted() {}\n  }\n  late;\n});",
    // Multiple declarators, destructuring, defaults.
    "it('d', () => {\n  const a = 1, cost = (q) => 140, { tax } = h;\n  let [first, second] = pair;\n  var x = 1, { y } = z, w = 2;\n  cost(a);\n  tax + first + y + w;\n});",
    // Catch shapes.
    "it('e', () => {\n  try { run(); } catch (err) { log(err); }\n  try { run(); } catch ({ code, detail }) { code; }\n  try { run(); } catch { noop(); }\n  catch2(code);\n});",
    // Arrow and function parameters, bare arrow, defaults and type uses.
    "it('f', () => {\n  const bump = (cost) => cost + 1;\n  const twice = price => price * 2;\n  const dflt = (f = lookup, ...rest) => f;\n  const typed = (x): typeof other => x;\n  const q = (a: typeof tref => 1);\n  function build(qty, { size, deep: [inner] }) { return qty; }\n  const g = function (opt?) { return opt; };\n  const h = function* gen(star) {};\n  call((notParam) => 1);\n  call(callee)(arg => arg);\n  lookup; other; tref; size; inner; rest; notParam; callee;\n});",
    // Loop headers.
    "it('g', () => {\n  for (const item of items) { use(item); }\n  for (let i = 0; i < limit(2); i++) { i; }\n  for (const key in map) { key; }\n  for await (const chunk of stream) { chunk; }\n  for (reuse of list) {}\n  for (var v = 0, w2 = 1; v < w2; v++) {}\n  format(information);\n});",
    // Comments, strings and templates must not fabricate bindings or uses.
    "it('h', () => {\n  // const hidden = 1;\n  /* multi\n     line */ const afterComment = 2;\n  const s = 'const fake = 1; catch (fake) {}';\n  const t = `${deep} const nope = 1 ${ok ? `in ${inner2}` : ''}`;\n  const u = \"for (const str of x) {}\";\n  use(hidden, fake, nope, deep, afterComment, str, inner2);\n});",
    // Non-ASCII, escapes, unterminated string recovery.
    "it('i', () => {\n  const café = 1;\n  const esc = 'a\\'b'; const after = 2;\n  const bad = 'oops\n  const recovered = 3;\n  use(café, esc, after, bad, recovered, naïve);\n});",
    // Names that only appear as substrings of other identifiers.
    "it('j', () => {\n  const information = 1;\n  const priced = 2;\n  const catchy = 3;\n  function forward(fortune) {}\n  price + info + format + catch1 + forwardX;\n});",
    // Function declarations and class-like noise.
    "it('k', () => {\n  function price(a) { return a; }\n  async function fetchIt() {}\n  const run = async function () {};\n  price(1); fetchIt(); run();\n});",
    // A spread operand is a use; a property of the same spelling is not.
    "it('l', () => {\n  const total = [1];\n  use([...total], ... cost(2), x.owner, x?.a);\n  { const cost = 1; }\n});",
    // Empty and degenerate bodies.
    "",
    "{",
    "}}}",
    "const",
    "catch (",
    "for (",
    "x => ",
];

fn names_for(body: &str) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = ["owner", "total", "cost", "x", "a", "z9", "_u", "$d"]
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    let mut token = String::new();
    for ch in body.chars().chain(std::iter::once(' ')) {
        if ch.is_alphanumeric() || ch == '_' || ch == '$' {
            token.push(ch);
        } else if !token.is_empty() {
            names.insert(std::mem::take(&mut token));
        }
    }
    names
}

#[test]
fn index_answers_equal_the_per_identifier_scan_for_every_name() -> Result<(), String> {
    let mut shadowed = 0usize;
    let mut checked = 0usize;
    for body in BODIES {
        let index = BodyShadowIndex::build(body);
        for name in names_for(body) {
            let Some(actual) = index.shadows(body, &name) else {
                continue;
            };
            let expected = local_identifier_declared_in_test_body_scanned(body, &name);
            if actual != expected {
                return Err(format!(
                    "{name:?} in {body:?}: scan says {expected}, index says {actual}"
                ));
            }
            checked += 1;
            shadowed += usize::from(actual);
        }
    }
    // The comparison is only meaningful if it covers both answers broadly.
    if checked < 300 || shadowed < 30 || checked - shadowed < 100 {
        return Err(format!(
            "thin corpus: checked {checked}, shadowed {shadowed}"
        ));
    }
    Ok(())
}

/// Single-name shape templates; `@@` is the candidate name.
const SHAPES: &[&str] = &[
    "const @@ = 1;\nuse(@@);",
    "{\n  const @@ = 1;\n  use(@@);\n}\n@@(2);",
    "{\n  use(@@);\n  let @@ = 1;\n}\n@@;",
    "use(@@);\nfunction @@() {}",
    "const a = 1, @@ = 2;\n@@;",
    "const { @@ } = h;\n@@;",
    "const [@@] = h;\n@@;",
    "let x = 1, { @@ } = h;\n@@;",
    "try { r(); } catch (@@) { @@; }",
    "try { r(); } catch ({ @@ }) {}\n@@;",
    "const f = (@@) => @@;\n@@;",
    "const f = (a, @@ = 1) => a;\n@@;",
    "const f = (a = @@) => a;\n@@;",
    "const f = (a): typeof @@ => a;\n@@;",
    "const f = @@ => 1;\n@@;",
    "const f = x: typeof @@ => 1;\n@@;",
    "const f = o.@@ => 1;",
    "function g(a, @@) {}\n@@;",
    "const g = function (@@) {};\n@@;",
    "const g = function* h(a, ...@@) {};",
    "for (const @@ of xs) {}\n@@;",
    "for (let i = 0, @@ = 1; i < @@; i++) {}",
    "for (let i = 0; i < @@(2); i++) {}",
    "for (@@ in xs) {}",
    "for (const @@ in xs) { @@; }",
    "for await (const @@ of xs) {}",
    "// const @@ = 1;\n@@;",
    "const s = 'const @@ = 1';\n@@;",
    "const t = `${@@} const @@2 = 1`;",
    "const t = `${ (() => { const @@ = 1; return @@; })() }`;\n@@;",
    "const o = { @@: 1 };\nx.@@;",
    "const @@ = 1;\nconst o = { a: 1, @@: 2 };",
    "const @@ = 1;\nx.@@;",
    "const @@ = 1;\nx?.@@;",
    "const @@ = 1;",
    "const @@ = 1;\n{ const o = { @@: 3 }; }",
    "const o = { a: 1, @@: 2 };\n@@;",
    "/* a\n b */ const @@ = 1;\n@@;",
    "const '@@\nconst @@ = 2;\n@@;",
    "call((@@) => 1);\ncall(@@)(x => x);",
    "call((@@=>@@)(other));\ncall(@@  => @@);",
    "call(@@/* gap */=> @@);\nconst f = (): typeof @@=> 0;",
    "if (a) {\n  for (const @@ of xs) { @@; }\n}\n@@;",
];

#[test]
fn generated_shapes_match_the_scan_for_every_name_and_nesting() -> Result<(), String> {
    let mut shadowed = 0usize;
    let mut total = 0usize;
    for template in SHAPES {
        for name in ["N", "cost", "café", "$v", "_u1"] {
            if !template.contains("@@") {
                return Err(format!("template without placeholder: {template:?}"));
            }
            let shape = template.replace("@@", name);
            if !names_for(&shape).contains(name) {
                return Err(format!("{name:?} is not a token of {shape:?}"));
            }
            for body in [
                format!("it('t', () => {{\n{shape}\n}});"),
                format!("it('t', () => {{\n  if (c) {{\n{shape}\n  }}\n  {name}(1);\n}});"),
                format!("{shape} {shape}"),
            ] {
                let index = BodyShadowIndex::build(&body);
                for candidate in names_for(&body).into_iter().chain([name.to_string()]) {
                    let Some(actual) = index.shadows(&body, &candidate) else {
                        continue;
                    };
                    let expected =
                        local_identifier_declared_in_test_body_scanned(&body, &candidate);
                    if actual != expected {
                        return Err(format!(
                            "{candidate:?} in {body:?}: scan {expected}, index {actual}"
                        ));
                    }
                    total += 1;
                    shadowed += usize::from(actual);
                }
            }
        }
    }
    if total < 5000 || shadowed < 500 || total - shadowed < 1000 {
        return Err(format!(
            "thin generated corpus: {total} checked, {shadowed} shadowed"
        ));
    }
    Ok(())
}

#[test]
fn every_shadow_shape_is_actually_exercised() -> Result<(), String> {
    // Anchors the corpus: each family answers `true` through the index, and
    // the matching look-alikes answer `false`.
    let cases: &[(usize, &str, bool)] = &[
        (0, "total", true),
        (1, "owner", true),
        (2, "late", true),
        (2, "hoisted", true),
        (3, "cost", true),
        (3, "w", true),
        (3, "tax", false),
        (4, "err", true),
        (4, "code", true),
        (5, "cost_not_here", false),
        (5, "price", true),
        (5, "qty", true),
        (5, "opt", true),
        (5, "star", true),
        (5, "other", false),
        (5, "tref", false),
        (5, "notParam", true),
        (6, "item", true),
        (6, "i", true),
        (6, "key", true),
        (6, "chunk", true),
        (6, "limit", false),
        (6, "information", false),
        (7, "hidden", false),
        (7, "fake", false),
        (7, "nope", false),
        (8, "café", true),
        (8, "recovered", true),
        (9, "information", false),
        (9, "price", false),
        (9, "forwardX", false),
        (10, "price", true),
    ];
    for (body_index, name, expected) in cases {
        let body = BODIES[*body_index];
        let index = BodyShadowIndex::build(body);
        let actual = index.shadows(body, name);
        if actual != Some(*expected) {
            return Err(format!(
                "body {body_index} name {name:?}: expected {expected}, got {actual:?}"
            ));
        }
        let scanned = local_identifier_declared_in_test_body_scanned(body, name);
        if scanned != *expected {
            return Err(format!(
                "body {body_index} name {name:?}: scan disagrees ({scanned}), fix the anchor"
            ));
        }
    }
    Ok(())
}

#[test]
fn names_outside_the_exact_domain_are_left_to_the_scan() -> Result<(), String> {
    let body = BODIES[0];
    let index = BodyShadowIndex::build(body);
    for name in ["", "a.b", "1abc", "tot al", "é"] {
        if index.shadows(body, name).is_some() {
            return Err(format!("{name:?} must fall back to the scan"));
        }
    }
    Ok(())
}

#[test]
fn a_run_builds_one_index_per_body_and_drops_it_with_the_run() -> Result<(), String> {
    let body_a = BODIES[0];
    let body_b = BODIES[6];
    let start = index_builds();
    {
        let _run = DirectoryModuleCacheScope::open();
        for name in names_for(body_a) {
            let _ = local_identifier_declared_in_test_body(body_a, &name);
        }
        if index_builds() != start + 1 {
            return Err(format!(
                "many names of one body must build one index; builds {start} -> {}",
                index_builds()
            ));
        }
        for name in names_for(body_b) {
            let _ = local_identifier_declared_in_test_body(body_b, &name);
        }
        for name in names_for(body_a) {
            let _ = local_identifier_declared_in_test_body(body_a, &name);
        }
        if index_builds() != start + 2 {
            return Err(format!(
                "two bodies build two indexes; builds {start} -> {}",
                index_builds()
            ));
        }
    }
    // Outside a run nothing is cached or built; the exact scan answers.
    let outside = index_builds();
    let _ = local_identifier_declared_in_test_body(body_a, "total");
    if index_builds() != outside {
        return Err("an out-of-run call must not build an index".to_string());
    }
    // A new run starts empty: the same body builds again.
    {
        let _run = DirectoryModuleCacheScope::open();
        let _ = local_identifier_declared_in_test_body(body_a, "total");
    }
    if index_builds() != outside + 1 {
        return Err(format!(
            "a fresh run must rebuild; builds {outside} -> {}",
            index_builds()
        ));
    }
    Ok(())
}

#[test]
fn public_answers_match_the_scan_inside_and_outside_a_run() -> Result<(), String> {
    for body in BODIES {
        for name in names_for(body) {
            let expected = local_identifier_declared_in_test_body_scanned(body, &name);
            let outside = local_identifier_declared_in_test_body(body, &name);
            let inside = {
                let _run = DirectoryModuleCacheScope::open();
                local_identifier_declared_in_test_body(body, &name)
            };
            if outside != expected || inside != expected {
                return Err(format!(
                    "{name:?} in {body:?}: scan {expected}, outside {outside}, inside {inside}"
                ));
            }
        }
    }
    Ok(())
}

/// Parameter, catch and loop-header shapes the legacy binding scans model,
/// each checked for every name token against the untouched scan.
const BINDING_SHAPES: &[&str] = &[
    "const f = (x: number) => x;\nx;",
    "const f = (x: number, y: string = 'a') => x;\ny;",
    "const f = (x = 1) => x;\nx;",
    "const f = (x = f(1,2)) => x;\nx; f;",
    "const f = (x = g(h(1), [2, 3]), y) => y;\nx;",
    "const f = ({ x }) => x;\nx;",
    "const f = ({ a: x, b = 2 }) => x;\nx; a; b;",
    "const f = ([x]) => x;\nx;",
    "const f = ([a, ...x]) => x;\nx;",
    "const f = (...x) => x;\nx;",
    "const f = (...x: number[]) => x;\nx;",
    "const f = async (x) => x;\nx;",
    "const f = async x => x;\nx;",
    "const f = async (x: T, y = 2) => y;\nx;",
    "const f = <T,>(x: T) => x;\nx; T;",
    "const f = <T extends object>(x: T, y?: T) => y;\nx;",
    "function g(x: number, y = 2, { z }, [w], ...rest: any[]) { return x; }\nx; z; w; rest; y;",
    "function g(\n  x: number,\n  y = 2,\n) {\n  return y;\n}\nx; y;",
    "function* g(x = 1) {}\nx;",
    "async function g(x) {}\nx;",
    "const g = function (x: number = 1) {};\nx;",
    "try { r(); } catch (e: unknown) { e; }\ne;",
    "try { r(); } catch ({ message }) { message; }\nmessage;",
    "try { r(); } catch ({ message: m, ...others }) { m; }\nm; others;",
    "try { r(); }\ncatch (\n  e\n) { e; }\ne;",
    "for (const [k, v] of m) { k; }\nk; v;",
    "for (const { a, b: c } of m) { c; }\na; c;",
    "for await (const x of y) { x; }\nx; y;",
    "for (let i = 0, j = 1; i < j; i++) { i; }\ni; j;",
    "for (\n  let i = 0;\n  i < n;\n  i++\n) { i; }\ni; n;",
    "for (const x of ys) {}\nfor (const y in xs) {}\nx; y;",
    "const f = (\n  x,\n  y = 2,\n) =>\n  x;\ny;",
    "call((x) => x, (y) => y);\nx; y;",
    "const f = (a) => (x) => a + x;\nx; a;",
];

#[test]
fn parameter_catch_and_loop_header_shapes_match_the_scan_for_every_token() -> Result<(), String> {
    let mut shadowed = 0usize;
    let mut total = 0usize;
    for shape in BINDING_SHAPES {
        for body in [
            format!("it('t', () => {{\n{shape}\n}});"),
            format!("it('t', () => {{\n  if (c) {{\n{shape}\n  }}\n}});"),
            (*shape).to_string(),
        ] {
            let index = BodyShadowIndex::build(&body);
            for candidate in names_for(&body) {
                let Some(actual) = index.shadows(&body, &candidate) else {
                    continue;
                };
                let expected = local_identifier_declared_in_test_body_scanned(&body, &candidate);
                if actual != expected {
                    return Err(format!(
                        "{candidate:?} in {body:?}: scan {expected}, index {actual}"
                    ));
                }
                total += 1;
                shadowed += usize::from(actual);
            }
        }
    }
    if shadowed < 60 || total - shadowed < 60 {
        return Err(format!(
            "thin binding corpus: {total} checked, {shadowed} shadowed"
        ));
    }
    Ok(())
}

#[test]
fn each_binding_shape_binds_its_parameter_through_the_index() -> Result<(), String> {
    // Pins that most shapes really bind the name (so the differential is not
    // vacuously all-false).
    let cases: &[(&str, &str)] = &[
        ("const f = (x: number) => 1;", "x"),
        ("const f = (x = 1) => 1;", "x"),
        ("const f = ({ x }) => 1;", "x"),
        ("const f = ([x]) => 1;", "x"),
        ("const f = (...x) => 1;", "x"),
        ("const f = <T,>(x: T) => 1;", "x"),
        ("const f = (x = f(1,2)) => 1;", "x"),
        ("function g(x: number, y = 2) {}", "y"),
        ("try { r(); } catch (e: unknown) {}", "e"),
        ("try { r(); } catch ({ message }) {}", "message"),
        ("for (const [k, v] of m) {}", "v"),
        ("for await (const x of y) {}", "x"),
        ("for (let i = 0, j = 1; i < j; i++) {}", "j"),
        ("const f = (\n  x,\n  y = 2,\n) => 1;", "y"),
    ];
    let mut binding = 0usize;
    for (body, name) in cases {
        let index = BodyShadowIndex::build(body);
        let scanned = local_identifier_declared_in_test_body_scanned(body, name);
        let actual = index.shadows(body, name);
        // Legacy is the oracle: some shapes (a nested-paren default with no
        // later use) are not binding there, and the index must agree.
        if actual != Some(scanned) {
            return Err(format!(
                "{name:?} in {body:?}: scan {scanned}, index {actual:?}"
            ));
        }
        binding += usize::from(scanned);
    }
    if binding < 10 {
        return Err(format!("only {binding} of {} shapes bind", cases.len()));
    }
    Ok(())
}
