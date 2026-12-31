//! RIPR-SPEC-0243 rule 19: a CommonJS module whose whole export is a function
//! (`module.exports = function ...` or `module.exports = name;`) IS that
//! function for every test that `require()`s it, so a call through the test's
//! binding reaches the owner, as the ES `export default` twin already does.
//! Real-package origin: minimist (`module.exports = function (args, opts)`),
//! rfdc and fast-safe-stringify (`module.exports = name`), all read
//! `no_static_path` while their own suites failed every mutant of the line.

use super::*;

const CHANGED: (usize, &str) = (3, "  return x * 3;");

/// Analyze `src/k.js` (`owner`) with line 3 changed, against one test file;
/// returns the class of the finding on the changed line.
fn class_for(label: &str, owner: &str, test_source: &str) -> Result<ExposureClass, String> {
    class_for_changed(label, owner, CHANGED.0, CHANGED.1, test_source)
}

fn class_for_changed(
    label: &str,
    owner: &str,
    line: usize,
    text: &str,
    test_source: &str,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/k.js"), owner)?;
    ts_write_file(&root.join("test/k.test.js"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/k.js", &[(line, text)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

const ANONYMOUS: &str = "module.exports = function (x) {\n  // triple\n  return x * 3;\n};\n";
const NAMED_FUNCTION: &str =
    "module.exports = function triple(x) {\n  // triple\n  return x * 3;\n};\n";
const DECLARED: &str =
    "function triple(x) {\n  // triple\n  return x * 3;\n}\n\nmodule.exports = triple;\n";

fn test_with(binding: &str, call: &str) -> String {
    format!(
        "const {binding} = require('../src/k.js');\n\ntest('triples', () => {{\n  expect({call}).toBe(6);\n}});\n"
    )
}

fn marks(source: &str) -> Vec<(String, bool, bool)> {
    extract_owners(Path::new("src/k.js"), source)
        .into_iter()
        .map(|owner| {
            (
                owner.name,
                owner.exported_as_default,
                owner.commonjs_default_export,
            )
        })
        .collect()
}

#[test]
fn anonymous_function_export_is_called_through_any_require_binding() -> Result<(), String> {
    let class = class_for("cjs-anon", ANONYMOUS, &test_with("triple", "triple(2)"))?;
    assert_eq!(class, ExposureClass::Exposed);
    let renamed = class_for("cjs-anon-rename", ANONYMOUS, &test_with("t", "t(2)"))?;
    assert_eq!(renamed, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn named_function_export_is_called_through_any_require_binding() -> Result<(), String> {
    let class = class_for(
        "cjs-named",
        NAMED_FUNCTION,
        &test_with("triple", "triple(2)"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    let renamed = class_for("cjs-named-rename", NAMED_FUNCTION, &test_with("t", "t(2)"))?;
    assert_eq!(renamed, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn declared_function_assigned_to_module_exports_is_the_default_export() -> Result<(), String> {
    assert_eq!(
        marks(DECLARED),
        vec![("triple".to_string(), true, true)],
        "module.exports = triple marks the declaration"
    );
    let class = class_for("cjs-declared", DECLARED, &test_with("t", "t(2)"))?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn es_default_export_required_from_commonjs_is_a_namespace_not_a_call() -> Result<(), String> {
    // `require()` of an ES module returns its namespace object: `t(2)` throws
    // at runtime, so the call must not reach the owner.
    let es_owner = "export default function (x) {\n  // triple\n  return x * 3;\n}\n";
    let class = class_for("cjs-es-owner", es_owner, &test_with("t", "t(2)"))?;
    assert_eq!(class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn second_module_exports_assignment_leaves_the_declaration_unmarked() {
    let source = "function triple(x) {\n  return x * 3;\n}\nfunction other(x) {\n  return x;\n}\n\nmodule.exports = triple;\nmodule.exports = other;\n";
    assert_eq!(
        marks(source),
        vec![
            ("triple".to_string(), false, false),
            ("other".to_string(), false, false),
        ],
        "two assignments make the live value ambiguous"
    );
    let conditional = "function triple(x) {\n  return x * 3;\n}\nif (process.env.X) {\n  module.exports = triple;\n}\n";
    assert_eq!(
        marks(conditional),
        vec![("triple".to_string(), false, false)],
        "a nested assignment is not a top-level default export"
    );
}

#[test]
fn rebound_function_declaration_is_not_the_default_export() {
    let source = "function triple(x) {\n  return x * 3;\n}\ntriple = wrap(triple);\nmodule.exports = triple;\n";
    assert!(
        marks(source).iter().all(|(_, _, commonjs)| !commonjs),
        "a later write changes what module.exports holds"
    );
    let twice = "function triple(x) {\n  return x * 3;\n}\nfunction triple(x) {\n  return x * 4;\n}\nmodule.exports = triple;\n";
    assert!(
        marks(twice).iter().all(|(_, _, commonjs)| !commonjs),
        "a second declaration of the name is ambiguous"
    );
}

#[test]
fn property_assignments_on_the_exported_function_keep_the_default_export() {
    let source = "function triple(x) {\n  return x * 3;\n}\ntriple.default = triple;\ntriple.stable = triple;\nmodule.exports = triple;\n";
    assert_eq!(marks(source), vec![("triple".to_string(), true, true)]);
}

#[test]
fn body_local_shadow_of_the_require_binding_is_not_credited() -> Result<(), String> {
    let test = "const t = require('../src/k.js');\n\ntest('triples', () => {\n  const t = (x) => x * 3;\n  expect(t(2)).toBe(6);\n});\n";
    let class = class_for("cjs-shadow", ANONYMOUS, test)?;
    assert_eq!(class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn require_of_a_different_module_is_not_credited() -> Result<(), String> {
    let test = "const t = require('../src/other.js');\n\ntest('triples', () => {\n  expect(t(2)).toBe(6);\n});\n";
    let class = class_for("cjs-other", ANONYMOUS, test)?;
    assert_eq!(class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn assertion_on_an_unrelated_value_is_not_credited() -> Result<(), String> {
    // The changed result is computed but never observed.
    let test = "const t = require('../src/k.js');\n\ntest('triples', () => {\n  t(2);\n  expect(1 + 1).toBe(2);\n});\n";
    let class = class_for("cjs-unobserved", ANONYMOUS, test)?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// #22713: a constant object that is the whole export is what `require()`
/// returns, so its owner is marked like a function's.
#[test]
fn a_constant_that_is_the_whole_export_is_marked() {
    assert_eq!(
        marks("const obj = { a: 1 };\nmodule.exports = obj;\n"),
        [("obj".to_string(), true, true)]
    );
}

#[test]
fn other_export_shapes_are_not_default_function_exports() {
    for source in [
        "let obj = { a: 1 };\nmodule.exports = obj;\n",
        "const obj = { a: 1 };\nmodule.exports = { obj };\n",
        "function f(x) { return x; }\nmodule.exports = { f };\n",
        "exports.x = function (x) {\n  return x;\n};\n",
        "let triple = (x) => x * 3;\nmodule.exports = triple;\n",
        "class Triple {}\nmodule.exports = Triple;\n",
        "function f(x) { return x; }\nexport = f;\n",
    ] {
        assert!(
            marks(source).iter().all(|(_, _, commonjs)| !commonjs),
            "{source:?}"
        );
    }
}

#[test]
fn crlf_and_non_ascii_sources_keep_the_gate() -> Result<(), String> {
    let owner =
        "// é ü\r\nmodule.exports = function (x) {\r\n  // triple\r\n  return x * 3;\r\n};\r\n";
    let class = class_for("cjs-crlf", owner, &test_with("t", "t(2)"))?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_rebound_let_require_binding_does_not_call_the_owner() -> Result<(), String> {
    let owner = "module.exports = function (x) {\n  // triple\n  return x * 3;\n};\n";
    for (label, prelude) in [
        (
            "cjs-rebound-let",
            "let f = require('../src/k.js');\nf = (x) => x * 3;\n",
        ),
        (
            "cjs-rebound-var",
            "var f = require('../src/k.js');\nf = (x) => x * 3;\n",
        ),
    ] {
        let test = format!("{prelude}test('x', () => {{\n  expect(f(2)).toBe(6);\n}});\n");
        let class = class_for(label, owner, &test)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{label}");
    }
    // An unwritten `let` binding still reaches the owner.
    let test = "let f = require('../src/k.js');\ntest('x', () => {\n  expect(f(2)).toBe(6);\n});\n";
    assert_eq!(
        class_for("cjs-unwritten-let", owner, test)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_later_whole_slot_overwrite_leaves_the_inline_function_unmarked() {
    for source in [
        "module.exports = function (x) {\n  // triple\n  return x * 3;\n};\nmodule.exports = 0;\n",
        "module.exports = function (x) {\n  // triple\n  return x * 3;\n};\nmodule . exports = 0;\n",
        "module.exports = function (x) {\n  // triple\n  return x * 3;\n};\nmodule\n  .exports = 0;\n",
    ] {
        assert!(
            marks(source).iter().all(|(_, _, marked)| !marked),
            "{source}"
        );
    }
}

#[test]
fn a_spaced_overwrite_leaves_the_declared_function_unmarked() {
    let source = "function triple(x) {\n  // triple\n  return x * 3;\n}\n\nmodule.exports = triple;\nmodule . exports = 0;\n";
    assert!(marks(source).iter().all(|(_, _, marked)| !marked));
}

#[test]
fn a_reassigned_require_binding_is_not_credited() -> Result<(), String> {
    for test_source in [
        "let f = require('../src/k.js');\nf = (x) => x * 3;\n\ntest('triples', () => {\n  expect(f(2)).toBe(6);\n});\n",
        "var f = require('../src/k.js');\nf++;\n\ntest('triples', () => {\n  expect(f(2)).toBe(6);\n});\n",
    ] {
        let class = class_for("cjs-reassigned-binding", ANONYMOUS, test_source)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{test_source}");
    }
    Ok(())
}

/// Tails that make `module.exports` unknowable; each is valid JavaScript on its
/// own, so a refusal cannot come from a parse failure.
pub(super) const SHAPES: &[(&str, &str)] = &[
    (
        "second",
        "function other(x) { return x; }\nmodule.exports = other;\n",
    ),
    ("object", "module.exports = { a: 1 };\n"),
    ("zero", "module.exports = 0;\n"),
    (
        "nested",
        "function other(x) { return x; }\nif (process.env.C) { module.exports = other; }\n",
    ),
    ("eval", "eval('module.exports = other');\n"),
    ("with", "with (ctx) { run(); }\n"),
    (
        "newline",
        "function other(x) { return x; }\nmodule\n  .exports = other;\n",
    ),
    ("spaced", "module . exports = 0;\n"),
    ("optional-read", "const e = module?.exports;\n"),
    ("compound", "module.exports &&= null;\n"),
    ("plus", "module.exports += 1;\n"),
    ("update", "module.exports++;\n"),
    ("delete", "delete module.exports;\n"),
    ("alias", "const m = module;\nm.exports = null;\n"),
    ("assign", "Object.assign(module, { exports: null });\n"),
    (
        "define",
        "Object.defineProperty(module, 'exports', { value: null });\n",
    ),
    ("reflect", "Reflect.set(module, 'exports', 0);\n"),
    ("bracket", "module['exports'] = null;\n"),
    ("bracket-spaced", "module [ 'exports' ] = 0;\n"),
    ("bracket-newline", "module\n['exports'] = 0;\n"),
    ("vtab", "module\u{b}.exports = 0;\n"),
    ("nbsp", "module\u{a0}.exports = 0;\n"),
    ("line-sep", "module\u{2028}.exports = 0;\n"),
    ("bom", "module\u{feff}.exports = 0;\n"),
    ("paren", "(module.exports) = 0;\n"),
    ("array", "[module.exports] = [0];\n"),
    ("destructure", "({ a: module.exports } = { a: 0 });\n"),
    ("for-of", "for (module.exports of []);\n"),
    ("require-main", "require.main.exports = 0;\n"),
    ("require-cache", "require.cache[__filename].exports = 0;\n"),
    ("main-module", "process.mainModule.exports = 0;\n"),
    (
        "umd-guard",
        "if (typeof module !== 'undefined') { run(); }\n",
    ),
    ("main-check", "if (require.main === module) { run(); }\n"),
    (
        "container",
        "const holder = [module];\nsetTimeout(() => { holder[0].exports = 0; });\n",
    ),
    (
        "deferred-write",
        "Promise.resolve().then(() => { module.exports = 0; });\n",
    ),
    (
        "deferred-timer",
        "setTimeout(() => { module.exports = 0; }, 0);\n",
    ),
    (
        "object-holder",
        "const o = { m: module };\no.m.exports = 0;\n",
    ),
    (
        "postfix-division",
        "let i = 0; i++ / 2; module.exports = 0;\n",
    ),
    ("postfix-division-eval", "let i = 0; i-- / 2; eval('x');\n"),
    (
        "postfix-division-assign",
        "let i = 0; i++ / 2; Object.assign(module, { exports: 0 });\n",
    ),
];

fn exposed_with_control(label: &str, owner: &str) -> Result<(), String> {
    let call = test_with("t", "t(2)");
    let control = class_for(&format!("{label}-control"), owner, &call)?;
    assert_eq!(
        control,
        ExposureClass::Exposed,
        "control {label}: {owner:?}"
    );
    Ok(())
}

fn refused(label: &str, owner: &str) -> Result<(), String> {
    // A reassigned name drops the owner entirely (no finding at all), which
    // is also a refusal; anything else must read `no_static_path`.
    match class_for(label, owner, &test_with("t", "t(2)")) {
        Ok(class) => assert_eq!(class, ExposureClass::NoStaticPath, "{label}: {owner:?}"),
        Err(error) if error.contains("expected a finding") => {}
        Err(error) => return Err(error),
    }
    assert!(
        marks(owner).iter().all(|(_, _, commonjs)| !commonjs),
        "{label}: {owner:?}"
    );
    Ok(())
}

#[test]
fn both_forms_share_one_file_level_gate() -> Result<(), String> {
    for (form, head) in [("inline", ANONYMOUS), ("declared", DECLARED)] {
        exposed_with_control(form, head)?;
        for (name, tail) in SHAPES {
            let source = format!("{head}{tail}");
            assert!(!marks(&source).is_empty(), "owner extracted: {form}-{name}");
            refused(&format!("cjs-{form}-{name}"), &source)?;
        }
    }
    Ok(())
}

#[test]
fn every_gate_tail_is_valid_javascript() -> Result<(), String> {
    // A tail that fails to parse would make the refusal vacuous: the tail
    // alone, with a harmless owner, must still analyze as an owner file.
    for (name, tail) in SHAPES {
        let source = format!("function keep(x) {{ return x; }}\n{tail}");
        let owners = extract_owners(Path::new("src/k.js"), &source);
        assert!(
            owners.iter().any(|owner| owner.name == "keep"),
            "tail {name} does not parse: {tail:?}"
        );
    }
    Ok(())
}

#[test]
fn declared_name_writes_and_rebinds_refuse_the_declared_form() -> Result<(), String> {
    let non_ascii = "function café(x) {\n  // triple\n  return x * 3;\n}\nmodule.exports = café;\n";
    exposed_with_control("cjs-declared-non-ascii", non_ascii)?;
    refused(
        "cjs-declared-non-ascii-write",
        &format!("{non_ascii}café = null;\n"),
    )?;
    for (name, tail) in [
        ("for-of-array", "for ([triple] of [[0]]);\n"),
        ("for-of-object", "for ({ triple } of []);\n"),
        ("for-in-array", "for ([triple] in {});\n"),
        ("grouped", "(triple) = null;\n"),
        ("annex-b", "{ function triple() { return 4; } }\n"),
    ] {
        refused(
            &format!("cjs-declared-{name}"),
            &format!("{DECLARED}{tail}"),
        )?;
    }
    Ok(())
}

#[test]
fn a_string_or_comment_mentioning_module_keeps_the_gate_open() -> Result<(), String> {
    for tail in [
        "// module.exports = other\n",
        "/* eval(x) */\n",
        "module.exports.extra = 1;\n",
    ] {
        exposed_with_control("cjs-inert-tail", &format!("{ANONYMOUS}{tail}"))?;
        exposed_with_control("cjs-inert-tail-declared", &format!("{DECLARED}{tail}"))?;
    }
    Ok(())
}

#[test]
fn the_masker_reads_postfix_division_and_regex_literals() {
    use crate::analysis::language::typescript::classifier::{
        ts_mask_literals_and_comments, ts_mask_literals_and_comments_division_only,
    };
    for same in [
        "x = y++ / 2 / 3; z = 1;",
        "i++ / 2; module.exports = 0;",
        "i-- / 2; module.exports = 0;",
    ] {
        assert_eq!(ts_mask_literals_and_comments(same), same);
    }
    assert_eq!(
        ts_mask_literals_and_comments("return /re/.test(s)"),
        "return /  /.test(s)"
    );
    assert_eq!(ts_mask_literals_and_comments("i+++/x/"), "i+++/ /");
    // Where the regex heuristic is wrong, the division-only mask still shows
    // the code.
    for hidden in [
        "let n = t! / 2; module.exports = 0;",
        "let a = {} / 2; module.exports = 0;",
        "var of = 4; var q = of / 2; module.exports = 0;",
    ] {
        assert!(
            ts_mask_literals_and_comments_division_only(hidden).contains("module.exports = 0"),
            "{hidden}"
        );
    }
}

#[test]
fn masker_misreads_cannot_hide_a_module_write() -> Result<(), String> {
    for (label, tail) in [
        ("brace-division", "let a = {} / 2; module.exports = 0;\n"),
        (
            "of-division",
            "var of = 4; var q = of / 2; module.exports = 0;\n",
        ),
        ("arguments", "arguments[2].exports = 0;\n"),
        ("require-bracket", "require['main'].exports = 0;\n"),
        ("process-bracket", "process['mainModule'].exports = 0;\n"),
        ("require-alias", "const r = require;\nr.main.exports = 0;\n"),
        (
            "module-cache",
            "require('module')._cache[__filename].exports = 0;\n",
        ),
    ] {
        for (form, head) in [("inline", ANONYMOUS), ("declared", DECLARED)] {
            refused(&format!("cjs-{form}-{label}"), &format!("{head}{tail}"))?;
        }
    }
    Ok(())
}

#[test]
fn member_and_named_imports_of_a_function_export_do_not_reach_it() -> Result<(), String> {
    let owner = "module.exports = function triple(x) {\n  // triple\n  return x * 3;\n};\n";
    for test_source in [
        "const { triple } = require('../src/k.js');\n\ntest('triples', () => {\n  expect(triple(2)).toBe(6);\n});\n",
        "const k = require('../src/k.js');\n\ntest('triples', () => {\n  expect(k.triple(2)).toBe(6);\n});\n",
    ] {
        let class = class_for("cjs-member-import", owner, test_source)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{test_source}");
    }
    Ok(())
}

#[test]
fn rebound_test_bindings_through_grouped_or_global_targets_are_not_credited() -> Result<(), String>
{
    for tail in ["(f) = (x) => x * 3;", "globalThis.f = (x) => x * 3;"] {
        let test_source = format!(
            "let f = require('../src/k.js');\n{tail}\n\ntest('triples', () => {{\n  expect(f(2)).toBe(6);\n}});\n"
        );
        let class = class_for("cjs-rebound-grouped", ANONYMOUS, &test_source)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{tail}");
    }
    use crate::analysis::language::typescript::tests_extract::strict_identifier_writes;
    for write in [
        "f! = g;",
        "(f as any) = g;",
        "(f) = g;",
        "globalThis.f = g;",
    ] {
        assert!(
            strict_identifier_writes(write)
                .iter()
                .any(|(name, _)| name == "f"),
            "{write}"
        );
    }
    Ok(())
}

const ARROW: &str = "module.exports = (x) => {\n  // triple\n  return x * 3;\n};\n";

#[test]
fn an_inline_arrow_export_is_called_through_the_require_binding() -> Result<(), String> {
    exposed_with_control("cjs-inline-arrow", ARROW)?;
    assert!(marks(ARROW).iter().any(|(_, _, marked)| *marked));
    Ok(())
}

#[test]
fn a_gate_refused_owner_still_is_not_reached_by_a_named_import() -> Result<(), String> {
    let owner = "module.exports = function triple(x) {\n  return x * 3 + arguments.length;\n};\n";
    for test_source in [
        "const { triple } = require('../src/k.js');\n\ntest('triples', () => {\n  expect(triple(2)).toBe(6);\n});\n",
        "const k = require('../src/k.js');\n\ntest('triples', () => {\n  expect(k.triple(2)).toBe(6);\n});\n",
    ] {
        let class = class_for_changed(
            "cjs-refused-named",
            owner,
            2,
            "  return x * 3 + arguments.length;",
            test_source,
        )?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{test_source}");
    }
    Ok(())
}

#[test]
fn a_string_that_spells_a_module_write_refuses_the_file() -> Result<(), String> {
    // Strings stay visible to the gate, so this fails closed.
    refused(
        "cjs-string-write",
        &format!("{ANONYMOUS}const s = 'module.exports = other';\n"),
    )
}

#[test]
fn a_backtick_inside_a_regex_cannot_hide_a_module_write() -> Result<(), String> {
    let tail = "if (process.env.C) /`/.test('a');\nObject.assign(module, { exports: 0 });\nconst s = `ok`;\n";
    refused("cjs-regex-backtick-inline", &format!("{ANONYMOUS}{tail}"))?;
    refused("cjs-regex-backtick-declared", &format!("{DECLARED}{tail}"))
}

#[test]
fn renamed_and_default_destructured_imports_of_a_function_export_do_not_reach_it()
-> Result<(), String> {
    let refused_named =
        "module.exports = function triple(x) {\n  return x * 3 + arguments.length;\n};\n";
    let refused_declared = format!("{DECLARED}eval('x');\n");
    let cases: [(&str, &str, usize, &str); 4] = [
        ("open-inline", NAMED_FUNCTION, 3, "  return x * 3;"),
        ("open-declared", DECLARED, 3, "  return x * 3;"),
        (
            "refused-inline",
            refused_named,
            2,
            "  return x * 3 + arguments.length;",
        ),
        (
            "refused-declared",
            refused_declared.as_str(),
            3,
            "  return x * 3;",
        ),
    ];
    for (label, owner, line, text) in cases {
        for (spelling, call) in [
            ("{ triple: t }", "t(2)"),
            ("{ triple }", "triple(2)"),
            ("{ default: f }", "f(2)"),
        ] {
            let test_source = format!(
                "const {spelling} = require('../src/k.js');\n\ntest('triples', () => {{\n  expect({call}).toBe(6);\n}});\n"
            );
            let class = class_for_changed(label, owner, line, text, &test_source)?;
            assert_eq!(class, ExposureClass::NoStaticPath, "{label} {spelling}");
        }
    }
    exposed_with_control("cjs-alias-control-inline", NAMED_FUNCTION)?;
    exposed_with_control("cjs-alias-control-declared", DECLARED)
}

const INLINE_OWN_ARGUMENTS: &str =
    "module.exports = function (x) {\n  var count = arguments.length;\n  return x * 3;\n};\n";
const DECLARED_OWN_ARGUMENTS: &str = "function triple(x) {\n  var count = arguments.length;\n  return x * 3;\n}\n\nmodule.exports = triple;\n";

/// #20506 (jshttp/http-errors): `arguments` inside a non-arrow function is
/// that function's own object, so it does not make `module.exports`
/// unknowable, and a call handed `module.exports` cannot replace it.
#[test]
fn own_arguments_and_exports_passed_to_a_call_keep_the_whole_export() -> Result<(), String> {
    for (form, head) in [
        ("inline", INLINE_OWN_ARGUMENTS),
        ("declared", DECLARED_OWN_ARGUMENTS),
    ] {
        exposed_with_control(&format!("cjs-own-arguments-{form}"), head)?;
        for (name, tail) in [
            (
                "nested-arrow",
                "function all() { return [1].map(() => arguments.length); }\n",
            ),
            (
                "forwarded",
                "function later() { return keep.apply(this, arguments); }\nfunction keep() {}\n",
            ),
            (
                "exports-argument",
                "function decorate(target, n) { target.extra = n; }\ndecorate(module.exports, 1);\n",
            ),
            (
                "exports-argument-and-member",
                "function decorate(target, n) { target.extra = n; }\ndecorate(module.exports, module.exports.length);\n",
            ),
        ] {
            exposed_with_control(
                &format!("cjs-own-arguments-{form}-{name}"),
                &format!("{head}{tail}"),
            )?;
        }
    }
    Ok(())
}

/// jonschlinkert/kind-of: a word in a message, a comparison or a returned
/// value reaches nothing, though it spells `arguments` or `module`.
#[test]
fn words_in_text_keep_the_whole_export() -> Result<(), String> {
    for (form, head) in [
        ("inline", INLINE_OWN_ARGUMENTS),
        ("declared", DECLARED_OWN_ARGUMENTS),
    ] {
        for (name, tail) in [
            (
                "error",
                "function no(n) { throw new TypeError('wrong number of arguments: ' + n); }\n",
            ),
            (
                "error-template",
                "function no(n) { throw RangeError(`no module ${n} to require`); }\n",
            ),
            (
                "console",
                "function no() { console.warn('no such module'); }\n",
            ),
            (
                "compared",
                "function kind(v) { return typeof v === 'arguments' ? 1 : 2; }\n",
            ),
            (
                "case",
                "function kind(v) { switch (v) { case 'arguments': return 1; } }\n",
            ),
            (
                "returned",
                "function kind(v) { return v ? 'arguments' : 'array'; }\n",
            ),
        ] {
            exposed_with_control(
                &format!("cjs-words-{form}-{name}"),
                &format!("{head}{tail}"),
            )?;
        }
    }
    // `callee` in the file refuses a function's own `arguments` (rule 19), so
    // these heads read none; the word in the text is still no code.
    for (form, head) in [("inline", ANONYMOUS), ("declared", DECLARED)] {
        exposed_with_control(
            &format!("cjs-words-{form}-returned-beside-callee"),
            &format!(
                "{head}function is(v) {{ return typeof v.callee === 'function'; }}\nfunction kind(v) {{ return is(v) ? 'arguments' : 'array'; }}\n"
            ),
        )?;
    }
    Ok(())
}

/// Text that can become code or a key still refuses, and so does code inside
/// a message.
#[test]
fn text_that_can_reach_the_module_still_refuses() -> Result<(), String> {
    for (name, tail) in [
        (
            "key",
            "function own(f) { return f['arguments'][2]; }\nown(own).exports = 0;\n",
        ),
        (
            "returned-eval",
            "function name() { return 'eval'; }\nglobalThis[name()]('0');\n",
        ),
        (
            "returned-beside-caller",
            "function key() { return 'arguments'; }\nfunction walk() { walk['caller'][key()][2].exports = 0; }\nwalk();\n",
        ),
        (
            "other-call",
            "function run(text) { return new Function(text)(); }\nrun('module.exports = 0');\n",
        ),
        (
            "code-in-message",
            "function no() { return new Error(`${(module.exports = 0)}`); }\nno();\n",
        ),
        (
            "code-in-comparison",
            "if ('module' + (module.exports = 0) === 'module0') {}\n",
        ),
    ] {
        for (form, head) in [("inline", ANONYMOUS), ("declared", DECLARED)] {
            refused(&format!("cjs-text-{form}-{name}"), &format!("{head}{tail}"))?;
        }
    }
    Ok(())
}

/// The refusals beside #20506 stay: the wrapper's own `arguments` (module
/// level, or an arrow there), the sloppy `callee`/`caller` walk back to it,
/// and every use of the module object that is not a call argument.
#[test]
fn wrapper_arguments_and_other_module_reads_still_refuse() -> Result<(), String> {
    for (name, tail) in [
        ("module-level-arguments", "arguments[2].exports = 0;\n"),
        (
            "module-level-arrow",
            "const wrapper = () => arguments[2];\nwrapper().exports = 0;\n",
        ),
        (
            "callee-caller-walk",
            "function walk() { arguments.callee.caller.arguments[2].exports = 0; }\nwalk();\n",
        ),
        (
            "caller-walk",
            "function walk() { walk.caller.arguments[2].exports = 0; }\nwalk();\n",
        ),
        (
            "module-argument",
            "function swap(m) { m.exports = 0; }\nswap(module);\n",
        ),
        ("exports-destructuring-target", "[module.exports] = [0];\n"),
        (
            "exports-constructor-argument",
            "function Box(v) {}\nnew Box(module.exports);\n",
        ),
        ("exports-alias", "const out = module.exports;\n"),
    ] {
        for (form, head) in [
            ("inline", INLINE_OWN_ARGUMENTS),
            ("declared", DECLARED_OWN_ARGUMENTS),
        ] {
            let source = format!("{head}{tail}");
            assert!(!marks(&source).is_empty(), "owner extracted: {form}-{name}");
            refused(&format!("cjs-own-arguments-{form}-{name}"), &source)?;
        }
    }
    Ok(())
}

/// A name that a body declares itself is another variable (#22675): fastify's
/// `function fastify (options) { const fastify = { ... } }` is still the whole
/// export.
#[test]
fn an_inner_variable_with_the_name_keeps_the_whole_export() -> Result<(), String> {
    for (label, inner) in [
        (
            "const",
            "function other() {\n  const triple = {};\n  return triple;\n}",
        ),
        (
            "let",
            "function other() {\n  let triple = 1;\n  triple += 2;\n  return triple;\n}",
        ),
        (
            "var",
            "const other = () => {\n  var triple;\n  triple = 1;\n};",
        ),
        (
            "function",
            "function other() {\n  function triple() {}\n  return triple;\n}",
        ),
        (
            "parameter",
            "function other(triple) {\n  triple = triple || 1;\n}",
        ),
        ("rest", "const other = (...triple) => { triple = []; };"),
        ("pattern", "function other({ triple }) {\n  triple = 1;\n}"),
        ("block", "if (typeof window) {\n  const triple = 1;\n}"),
        (
            "method",
            "const other = { run() {\n  const triple = 1;\n} };",
        ),
    ] {
        let source = format!("{DECLARED}\n{inner}\n");
        assert_eq!(
            marks(&source).into_iter().find(|mark| mark.0 == "triple"),
            Some(("triple".to_string(), true, true)),
            "{label}"
        );
    }
    let inside = DECLARED.replace("  // triple", "  const triple = 3;");
    assert_ne!(
        inside, DECLARED,
        "premise: the inner constant is in the source"
    );
    assert_eq!(
        class_for("cjs-inner-name", &inside, &test_with("k", "k(2)"))?,
        class_for("cjs-inner-none", DECLARED, &test_with("k", "k(2)"))?,
    );
    Ok(())
}

/// A write that can reach the export still refuses the file.
#[test]
fn a_write_outside_the_inner_variable_keeps_the_refusal() {
    for (label, write) in [
        ("plain", "function other() {\n  triple = 1;\n}"),
        (
            "beside",
            "function other() {\n  const triple = 1;\n}\nfunction next() {\n  triple = 1;\n}",
        ),
        (
            "after the block",
            "function other() {\n  if (next) {\n    const triple = 1;\n  }\n  triple = 2;\n}",
        ),
        (
            "after an arrow",
            "const other = triple => triple.value\nfunction next() {\n  triple = 1;\n}",
        ),
        (
            "after an arrow body",
            "const other = () => { const triple = 1 }\nfunction next() {\n  triple = 1;\n}",
        ),
        (
            "parameter default",
            "function other(a = (triple = 1)) {\n  const triple = 2;\n}",
        ),
        (
            "var in a block",
            "if (typeof window) {\n  var triple = 1;\n}",
        ),
        (
            "function in a block",
            "if (typeof window) {\n  function triple() {}\n}",
        ),
        (
            "inside the function",
            "function other() {\n  const next = () => {\n    triple = 1;\n  };\n}",
        ),
    ] {
        let source = format!("{DECLARED}\n{write}\n");
        assert_eq!(
            marks(&source).into_iter().find(|mark| mark.0 == "triple"),
            Some(("triple".to_string(), false, false)),
            "{label}"
        );
    }
}

/// #22675: an app object hands out many functions. A check of another
/// function's error is no check of this one.
#[test]
fn an_error_of_another_handed_out_function_earns_no_credit() -> Result<(), String> {
    let owner = "function build() {\n  function setLimit(value) {\n    throw new ERR_LIMIT('limit', typeof value);\n  }\n  async function close() {}\n  return { setLimit, close };\n}\n\nmodule.exports = build;\n";
    let class_after = |label: &str, first: &str, call: &str| {
        class_for_changed(
            label,
            owner,
            3,
            "    throw new ERR_LIMIT('limit', typeof value);",
            &format!(
                "const assert = require('node:assert');\nconst Build = require('../src/k.js');\nconst low = (made) => made.setLimit('x');\n\ntest('t', async () => {{\n  const app = Build();\n  {first}\n  await assert.rejects({call}, {{ message: 'must be a number' }});\n}});\n"
            ),
        )
    };
    let class = |label: &str, call: &str| class_after(label, "", call);
    assert_eq!(
        class("cjs-named-inner", "async () => app.setLimit('x')")?,
        ExposureClass::Exposed,
        "premise: a test that calls the function keeps its credit"
    );
    assert_eq!(
        class("cjs-other-inner", "app.close()")?,
        ExposureClass::WeaklyExposed
    );
    // Running or reading the function first does not make the other error its own.
    for (label, first, checked, expected) in [
        (
            "cjs-read-inner",
            "const setter = app.setLimit;",
            "app.close()",
            ExposureClass::WeaklyExposed,
        ),
        (
            "cjs-ran-inner",
            "app.setLimit(1);",
            "app.close()",
            ExposureClass::WeaklyExposed,
        ),
        (
            "cjs-other-local",
            "const setter = app.setLimit; const closing = app.close();",
            "closing",
            ExposureClass::WeaklyExposed,
        ),
        (
            "cjs-local-callback",
            "const run = async () => app.setLimit('x');",
            "run",
            ExposureClass::Exposed,
        ),
        (
            "cjs-local-setter",
            "const { setLimit } = app;",
            "async () => setLimit('x')",
            ExposureClass::Exposed,
        ),
        (
            "cjs-renamed-setter",
            "const setter = app.setLimit;",
            "async () => setter('x')",
            ExposureClass::Exposed,
        ),
        (
            "cjs-renamed-pick",
            "const { setLimit: pick } = app;",
            "async () => pick('x')",
            ExposureClass::Exposed,
        ),
        (
            "cjs-other-pick",
            "const { close: pick } = app;",
            "async () => pick('x')",
            ExposureClass::WeaklyExposed,
        ),
        // Code outside the test, or a computed name, can run any function.
        (
            "cjs-file-helper",
            "",
            "async () => low(app)",
            ExposureClass::Exposed,
        ),
        (
            "cjs-computed-member",
            "const key = 'setLimit';",
            "async () => app[key]('x')",
            ExposureClass::Exposed,
        ),
    ] {
        assert_eq!(class_after(label, first, checked)?, expected, "{label}");
    }
    Ok(())
}

const CODES: &str = "const codes = {\n  A: 500,\n  B: 1\n};\n";

fn constant_class(label: &str, tail: &str, test: &str) -> Result<ExposureClass, String> {
    class_for_changed(label, &format!("{CODES}{tail}"), 2, "  A: 500,", test)
}

/// #22713: a constant that is the module's whole export keeps the tests that
/// read it, as a named export does. #22719: a test of another key does not see
/// the change.
#[test]
fn a_whole_export_constant_is_read_by_key() -> Result<(), String> {
    for (label, tail, binding) in [
        (
            "constant-es-named",
            "export { codes };\n",
            "import { codes } from '../src/k.js';",
        ),
        (
            "constant-es-default",
            "export default codes;\n",
            "import codes from '../src/k.js';",
        ),
        (
            "constant-cjs-whole",
            "module.exports = codes;\n",
            "const codes = require('../src/k.js');",
        ),
    ] {
        for (read, class) in [
            ("expect(codes.A).toBe(500)", ExposureClass::Exposed),
            (
                "expect(codes).toEqual({ A: 500, B: 1 })",
                ExposureClass::Exposed,
            ),
            ("expect(codes.B).toBe(1)", ExposureClass::WeaklyExposed),
            ("expect(codes['B']).toBe(1)", ExposureClass::WeaklyExposed),
        ] {
            let test = format!("{binding}\n\ntest('t', () => {{\n  {read};\n}});\n");
            assert_eq!(
                constant_class(label, tail, &test)?,
                class,
                "{label}: {read}"
            );
        }
    }
    Ok(())
}

/// #22713: a constant that may be a function is called by its test, and a call
/// that takes the changed function may drop it, so the export gives no credit.
#[test]
fn a_constant_that_may_be_a_function_is_not_the_whole_export_value() -> Result<(), String> {
    for (label, value) in [
        ("call", "wrap((x) => {\n  return x * 3;\n})"),
        ("call-with-method", "wrap({ run(x) {\n  return x * 3;\n} })"),
        ("choice", "wrap ? wrap : (x) => {\n  return x * 3;\n}"),
        ("sequence", "(wrap, (x) => {\n  return x * 3;\n})"),
    ] {
        for (form, tail, binding) in [
            (
                "cjs",
                "module.exports = triple;\n",
                "const triple = require('../src/k.js');",
            ),
            (
                "es",
                "export default triple;\n",
                "import triple from '../src/k.js';",
            ),
        ] {
            let owner = format!("const wrap = (f) => () => 9;\nconst triple = {value};\n{tail}");
            let test =
                format!("{binding}\n\ntest('t', () => {{\n  expect(triple(3)).toBe(9);\n}});\n");
            let class = class_for(&format!("may-be-function-{form}-{label}"), &owner, &test)?;
            assert_eq!(class, ExposureClass::NoStaticPath, "{form} {label}");
        }
    }
    // A call that takes no function builds a value.
    assert_eq!(
        marks("const mk = (n) => ({ n });\nconst obj = mk(1);\nmodule.exports = obj;\n")
            .into_iter()
            .filter(|(_, _, commonjs)| *commonjs)
            .count(),
        1
    );
    Ok(())
}

/// #22713: a sentence in a string that holds the word `arguments` or `module`
/// is no use of the module object; code in a string still refuses the file.
#[test]
fn a_sentence_in_a_string_keeps_the_whole_export() -> Result<(), String> {
    let test = "const codes = require('../src/k.js');\n\ntest('t', () => {\n  expect(codes.A).toBe(500);\n});\n";
    for (label, text, class) in [
        (
            "constant-sentence",
            "'Async function has too many arguments. The module can\\'t load.'",
            ExposureClass::Exposed,
        ),
        (
            "constant-code-text",
            "'x = arguments[2]'",
            ExposureClass::NoStaticPath,
        ),
    ] {
        let tail = format!("const note = {text};\nmodule.exports = codes;\n");
        assert_eq!(constant_class(label, &tail, test)?, class, "{label}");
    }
    Ok(())
}

/// Another binding under the default export, a second write or a local of the
/// same name is not the constant.
#[test]
fn another_value_is_not_the_whole_export_constant() -> Result<(), String> {
    let read = "test('t', () => {\n  expect(k.A).toBe(500);\n});\n";
    for (label, tail, binding, body) in [
        (
            "constant-other-default",
            "export default function run() { return 1; }\n",
            "import k from '../src/k.js';",
            read,
        ),
        (
            "constant-written-twice",
            "module.exports = codes;\nmodule.exports = {};\n",
            "const k = require('../src/k.js');",
            read,
        ),
        (
            "constant-local-name",
            "export default codes;\n",
            "import k from '../src/k.js';",
            "test('t', () => {\n  const k = { A: 500 };\n  expect(k.A).toBe(500);\n});\n",
        ),
    ] {
        assert_eq!(
            constant_class(label, tail, &format!("{binding}\n\n{body}"))?,
            ExposureClass::NoStaticPath,
            "{label}"
        );
    }
    Ok(())
}
