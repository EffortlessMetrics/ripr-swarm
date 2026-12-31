//! `export default { ... }` and `module.exports = { ... }` (#22714): the
//! object has no name of its own, and a changed value in it is behavior that
//! the tests read through their own name for the module.

use super::*;

/// The class of the finding on the line that holds `500`, or `None` when the
/// change has no finding.
fn class_of(
    label: &str,
    path: &str,
    source: &str,
    changed: &str,
    test: &str,
) -> Result<Option<(String, ExposureClass)>, String> {
    let line = source
        .lines()
        .position(|line| line.contains(changed))
        .ok_or_else(|| format!("{label}: no line holds {changed}"))?;
    let text = source.lines().nth(line).unwrap_or_default();
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join(path), source)?;
    ts_write_file(&root.join("test/k.test.js"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(path, &[(line + 1, text)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let findings = result?.findings;
    Ok(findings.into_iter().next().map(|finding| {
        let owner = finding.probe.owner.map(|owner| owner.0);
        (owner.unwrap_or_default(), finding.class)
    }))
}

fn test_with(binding: &str, check: &str) -> String {
    format!("{binding}\n\ntest('t', () => {{\n  {check};\n}});\n")
}

const ES: &str = "import codes from '../src/k.js';";
const COMMONJS: &str = "const codes = require('../src/k.js');";

#[test]
fn an_object_that_is_the_whole_export_is_read_by_key() -> Result<(), String> {
    let object = "{\n  A: 500,\n  B: 1,\n  add(a) {\n    return a + 1;\n  }\n}";
    for (label, source, binding) in [
        ("whole-es", format!("export default {object};\n"), ES),
        (
            "whole-commonjs",
            format!("module.exports = {object};\n"),
            COMMONJS,
        ),
    ] {
        for (check, class) in [
            ("expect(codes.A).toBe(500)", ExposureClass::Exposed),
            ("expect(codes.B).toBe(1)", ExposureClass::WeaklyExposed),
            ("expect(codes.add(1)).toBe(2)", ExposureClass::WeaklyExposed),
            (
                "expect(codes.A).toBeDefined()",
                ExposureClass::WeaklyExposed,
            ),
        ] {
            let test = test_with(binding, check);
            let found = class_of(label, "src/k.js", &source, "500", &test)?;
            assert_eq!(
                found.map(|(_, class)| class),
                Some(class),
                "{label}: {check}"
            );
        }
        let other = "test('t', () => {\n  expect(1).toBe(1);\n});\n";
        let found = class_of(label, "src/k.js", &source, "500", other)?;
        assert_eq!(
            found.map(|(_, class)| class),
            Some(ExposureClass::NoStaticPath),
            "{label}: no test reads the module"
        );
    }
    Ok(())
}

#[test]
fn a_function_of_the_object_keeps_its_own_owner() -> Result<(), String> {
    let source = "module.exports = {\n  A: 500,\n  add(a) {\n    return a + 1;\n  }\n};\n";
    let test = test_with(COMMONJS, "expect(codes.add(1)).toBe(2)");
    let (owner, class) = class_of("whole-function", "src/k.js", source, "a + 1", &test)?
        .ok_or("the function line has no finding")?;
    assert!(owner.ends_with("::add"), "{owner}");
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_settings_file_and_a_replaced_object_have_no_owner() -> Result<(), String> {
    let object = "{\n  A: 500\n}";
    let test = "test('t', () => {\n  expect(1).toBe(1);\n});\n";
    for (label, path, source) in [
        (
            "whole-settings",
            "vite.config.js",
            format!("export default {object};\n"),
        ),
        (
            "whole-settings-hidden",
            ".eslintrc.js",
            format!("module.exports = {object};\n"),
        ),
        (
            "whole-replaced",
            "src/k.js",
            format!("module.exports = {object};\nmodule.exports = {{ A: 3 }};\n"),
        ),
        (
            "whole-member-written-again",
            "src/k.js",
            format!("module.exports = {object};\nmodule.exports.A = 3;\n"),
        ),
    ] {
        assert_eq!(
            class_of(label, path, &source, "500", test)?,
            None,
            "{label}"
        );
    }
    // The application's own settings are behavior.
    let source = format!("export default {object};\n");
    let found = class_of(
        "whole-app-settings",
        "src/app.config.js",
        &source,
        "500",
        test,
    )?;
    assert!(found.is_some());
    Ok(())
}

/// `{ add, sub }` is a list of names, like `export { add, sub }`: the
/// functions are changed where they are declared.
#[test]
fn an_object_that_only_lists_names_has_no_owner() -> Result<(), String> {
    let test = "test('t', () => {\n  expect(1).toBe(1);\n});\n";
    let functions =
        "function add(a) {\n  return a + 1;\n}\nfunction sub(a) {\n  return a - 1;\n}\n";
    for (label, head) in [
        ("whole-names-es", "export default"),
        ("whole-names-commonjs", "module.exports ="),
    ] {
        let list = format!("{functions}{head} {{\n  add,\n  sub,\n}};\n");
        assert_eq!(class_of(label, "src/k.js", &list, "  sub,", test)?, None);
        let renamed = format!("{functions}{head} {{\n  add,\n  minus: sub,\n}};\n");
        assert!(class_of(label, "src/k.js", &renamed, "minus", test)?.is_some());
    }
    Ok(())
}

/// A key that the module writes again after the export has another value.
#[test]
fn a_constant_with_a_key_written_again_earns_no_credit() -> Result<(), String> {
    let test = test_with(COMMONJS, "expect(codes.A).toBe(3)");
    let source = "const codes = {\n  A: 500\n};\nmodule.exports = codes;\n";
    for (label, tail, exposed) in [
        ("whole-key-once", "", true),
        ("whole-key-other", "module.exports.B = 3;\n", true),
        ("whole-key-again", "module.exports.A = 3;\n", false),
    ] {
        let source = format!("{source}{tail}");
        let class = class_of(label, "src/k.js", &source, "500", &test)?.map(|(_, class)| class);
        assert_eq!(class == Some(ExposureClass::Exposed), exposed, "{label}");
    }
    Ok(())
}
