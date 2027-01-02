//! RIPR-SPEC-0243 rule 19, `const` form (#20609): `const name = (x) => ...`
//! or `const name = function ...` followed by `module.exports = name;` is the
//! module's whole export exactly like `function name` is, because a `const`
//! binding cannot be assigned again. Real-package origin: micromatch/picomatch
//! (`lib/parse.js`, `lib/scan.js`, `lib/picomatch.js` are all written this
//! way), whose directly required functions read `no_static_path`.

use super::commonjs_default_function_tests::SHAPES;
use super::*;

const ARROW: &str =
    "const triple = (x) => {\n  // triple\n  return x * 3;\n};\n\nmodule.exports = triple;\n";
const FUNCTION_EXPRESSION: &str =
    "const triple = function (x) {\n  // triple\n  return x * 3;\n};\n\nmodule.exports = triple;\n";
const NAMED_EXPRESSION: &str = "const triple = function inner(x) {\n  // triple\n  return x * 3;\n};\n\nmodule.exports = triple;\n";
const TEST: &str =
    "const t = require('../src/k.js');\n\ntest('triples', () => {\n  expect(t(2)).toBe(6);\n});\n";

fn class_for(label: &str, owner: &str, test_source: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/k.js"), owner)?;
    ts_write_file(&root.join("test/k.test.js"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/k.js", &[(3, "  return x * 3;")])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

fn whole_export_marks(source: &str) -> Vec<(String, bool, bool)> {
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

fn refused(label: &str, owner: &str) -> Result<(), String> {
    not_the_whole_export(label, owner, ExposureClass::NoStaticPath)
}

fn not_the_whole_export(label: &str, owner: &str, expected: ExposureClass) -> Result<(), String> {
    match class_for(label, owner, TEST) {
        Ok(class) => assert_eq!(class, expected, "{label}: {owner:?}"),
        Err(error) if error.contains("expected a finding") => {}
        Err(error) => return Err(error),
    }
    assert!(
        whole_export_marks(owner)
            .iter()
            .all(|(_, _, commonjs)| !commonjs),
        "{label}: {owner:?}"
    );
    Ok(())
}

#[test]
fn const_bound_function_is_the_whole_export() -> Result<(), String> {
    for (form, source) in [
        ("arrow", ARROW),
        ("function-expression", FUNCTION_EXPRESSION),
        ("named-expression", NAMED_EXPRESSION),
    ] {
        assert_eq!(
            whole_export_marks(source),
            vec![("triple".to_string(), true, true)],
            "{form}"
        );
        let class = class_for(&format!("cjs-const-{form}"), source, TEST)?;
        assert_eq!(class, ExposureClass::Exposed, "{form}");
        // A property added to the function, a call of it and a missing
        // semicolon leave the function itself whole.
        let decorated = source.replace(
            "\nmodule.exports = triple;",
            "triple.fast = (x) => triple(x);\n\nmodule.exports = triple",
        );
        assert_ne!(decorated, source, "{form}");
        let class = class_for(&format!("cjs-const-{form}-property"), &decorated, TEST)?;
        assert_eq!(class, ExposureClass::Exposed, "{form} with a property");
    }
    Ok(())
}

/// A named binding of the module is a property of the exported function,
/// never the function, and a body-local shadow of the test's binding is not
/// the module.
#[test]
fn const_form_keeps_the_binding_identity_checks() -> Result<(), String> {
    for (name, test) in [
        (
            "named-require",
            "const { triple } = require('../src/k.js');\n\ntest('triples', () => {\n  expect(triple(2)).toBe(6);\n});\n",
        ),
        (
            "shadowed",
            "const t = require('../src/k.js');\n\ntest('triples', () => {\n  const t = (x) => x * 3;\n  expect(t(2)).toBe(6);\n});\n",
        ),
        (
            "other-module",
            "const t = require('../src/other.js');\n\ntest('triples', () => {\n  expect(t(2)).toBe(6);\n});\n",
        ),
    ] {
        let class = class_for(&format!("cjs-const-{name}"), ARROW, test)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{name}");
    }
    Ok(())
}

/// A module that also hands the function on under its own name keeps the
/// named binding. `commonjs_own_name_export_tests` holds the whole-module
/// binding of the first two rows (#23409).
#[test]
fn named_export_of_the_same_function_keeps_its_named_relation() -> Result<(), String> {
    let named = "const { triple } = require('../src/k.js');\n\ntest('triples', () => {\n  expect(triple(2)).toBe(6);\n});\n";
    for (name, tail) in [
        (
            "exports-property",
            "module.exports = triple;\nmodule.exports.triple = triple;\n",
        ),
        (
            "self-property",
            "triple.triple = triple;\nmodule.exports = triple;\n",
        ),
        (
            "self-property-bound",
            "module.exports = triple;\ntriple.triple = triple.bind(null);\n",
        ),
        (
            "self-property-calls",
            "module.exports = triple;\ntriple.triple = (x) => triple(x);\n",
        ),
        (
            "quoted-property-bound",
            "module.exports = triple;\ntriple['triple'] = triple.bind(null);\n",
        ),
        (
            "defined-property-bound",
            "module.exports = triple;\nObject.defineProperty(module.exports, 'triple', { value: triple.bind(null) });\n",
        ),
    ] {
        let source = format!("const triple = (x) => {{\n  // triple\n  return x * 3;\n}};\n{tail}");
        let class = class_for(&format!("cjs-const-named-{name}"), &source, named)?;
        assert_eq!(class, ExposureClass::Exposed, "{name}");
    }
    Ok(())
}

/// The nearest shapes that give the function no property of its own name keep
/// the whole-module reading: another property, the name on another object, the
/// name in a comment or in a message.
#[test]
fn a_property_of_another_name_or_object_keeps_the_whole_export() -> Result<(), String> {
    for (name, tail) in [
        ("other-property", "triple.fast = triple.bind(null);\n"),
        (
            "other-object",
            "const table = {};\ntable.triple = triple.bind(null);\n",
        ),
        // A named binding of this form never related, so nothing is traded.
        (
            "exports-property",
            "module.exports.triple = triple.bind(null);\n",
        ),
        ("longer-name", "triple.tripled = triple.bind(null);\n"),
        ("comment", "// triple.triple = triple.bind(null);\n"),
        ("message", "const label = 'triple';\n"),
    ] {
        let source = format!("{ARROW}{tail}");
        assert!(
            whole_export_marks(&source).contains(&("triple".to_string(), true, true)),
            "{name}"
        );
        let class = class_for(&format!("cjs-const-keeps-{name}"), &source, TEST)?;
        assert_eq!(class, ExposureClass::Exposed, "{name}");
    }
    Ok(())
}

/// Only a `const` whose initializer is the function itself qualifies: a
/// binding that can be assigned again, a second declaration of the name, a
/// value built by a call or picked by a condition, and a wrapped or cast
/// function all keep the refusal.
#[test]
fn other_bindings_are_not_the_whole_export() -> Result<(), String> {
    for (name, source) in [
        (
            "let",
            "let triple = (x) => {\n  // triple\n  return x * 3;\n};\n\nmodule.exports = triple;\n",
        ),
        (
            "var",
            "var triple = (x) => {\n  // triple\n  return x * 3;\n};\n\nmodule.exports = triple;\n",
        ),
        (
            "var-redeclared",
            "var triple = (x) => {\n  // triple\n  return x * 3;\n};\nvar triple = (x) => x;\nmodule.exports = triple;\n",
        ),
        (
            "call-built",
            "const wrap = (f) => f;\nconst triple = wrap((x) => {\n  return x * 3;\n});\nmodule.exports = triple;\n",
        ),
        (
            "conditional",
            "const other = (x) => x;\nconst triple = other ? other : (x) => {\n  return x * 3;\n};\nmodule.exports = triple;\n",
        ),
        (
            "sequence",
            "const other = (x) => x;\nconst triple = (other, (x) => {\n  return x * 3;\n});\nmodule.exports = triple;\n",
        ),
        (
            "named-export-of-the-function",
            "const triple = (x) => {\n  // triple\n  return x * 3;\n};\nmodule.exports = triple;\nmodule.exports.triple = triple;\nmodule.exports.triple = null;\n",
        ),
        (
            "self-reference",
            "const triple = (x) => {\n  // triple\n  return x * 3;\n};\ntriple.triple = triple;\nmodule.exports = triple;\ntriple.triple = null;\n",
        ),
        (
            "passed-as-a-value",
            "const triple = (x) => {\n  // triple\n  return x * 3;\n};\nconst all = [triple];\nmodule.exports = triple;\n",
        ),
        (
            "pattern-spelling-the-name",
            "const triple = (x) => {\n  // triple\n  return x * 3;\n};\nconst { triple: again } = { triple };\nmodule.exports = triple;\n",
        ),
    ] {
        refused(&format!("cjs-const-{name}"), source)?;
    }
    Ok(())
}

/// The test runs `inner` through the exported name, so a path is not ruled out.
/// It is no credit either (RIPR-SPEC-0243, caller reach).
#[test]
fn another_name_of_the_function_is_unknown_not_unreached() -> Result<(), String> {
    not_the_whole_export(
        "cjs-const-aliased",
        "const inner = (x) => {\n  // triple\n  return x * 3;\n};\nconst triple = inner;\nmodule.exports = triple;\n",
        ExposureClass::StaticUnknown,
    )
}

/// The `const` form passes the same file-level gate as the inline and
/// declared forms: every tail that could make `module.exports` something
/// else refuses it.
#[test]
fn const_form_shares_the_file_level_gate() -> Result<(), String> {
    for (form, head) in [
        ("arrow", ARROW),
        ("function-expression", FUNCTION_EXPRESSION),
    ] {
        for (name, tail) in SHAPES {
            let source = format!("{head}{tail}");
            assert!(
                !whole_export_marks(&source).is_empty(),
                "owner extracted: {form}-{name}"
            );
            refused(&format!("cjs-const-{form}-{name}"), &source)?;
        }
    }
    Ok(())
}
