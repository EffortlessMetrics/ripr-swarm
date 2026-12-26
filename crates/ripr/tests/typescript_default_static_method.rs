//! A static method is reached through the class's exported binding (#18991).
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const CLASS: &str = r#"export default class ValidationError extends Error {
  static formatError(message: string, params: { label?: string; path?: string }) {
    const path = params.label || params.path || 'it';
    return message.replace('${path}', path);
  }
}
"#;
const TEST: &str = r#"import { expect, it } from 'vitest';
import Local from '../src/ValidationError';

it('uses the default label', () => {
  const str = Local.formatError('${path} goes here', {});
  expect(str).toBe('this goes here');
});
"#;

/// The class with one more export, `Alias`, for the default-exported binding.
fn aliased() -> String {
    format!("{CLASS}export {{ ValidationError as Alias }};\n")
}

fn check(class: &str, test: &str) -> Result<Value, Box<dyn Error>> {
    check_with(class, test, None)
}

/// `barrel` is the text of `src/index.ts`, when the test imports through one.
fn check_with(class: &str, test: &str, barrel: Option<&str>) -> Result<Value, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(root.join("src/ValidationError.ts"), class)?;
    fs::write(root.join("test/ValidationError.test.ts"), test)?;
    if let Some(barrel) = barrel {
        fs::write(root.join("src/index.ts"), barrel)?;
    }
    fs::write(
        root.join("change.diff"),
        r#"diff --git a/src/ValidationError.ts b/src/ValidationError.ts
--- a/src/ValidationError.ts
+++ b/src/ValidationError.ts
@@ -3 +3 @@
-    const path = params.label || params.path || 'this';
+    const path = params.label || params.path || 'it';
"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        // The scratch directory sits under the workspace `target/` (cargo
        // `[env] TMPDIR`), so name the root instead of letting the upward
        // workspace lookup select this repository.
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let finding = &report["findings"][0];
    assert_eq!(
        finding["probe"]["owner"],
        "typescript:src/ValidationError.ts::formatError"
    );
    Ok(finding.clone())
}

#[test]
fn static_method_follows_the_export_under_its_local_name() -> Result<(), Box<dyn Error>> {
    for (class, test) in [
        (CLASS.to_owned(), TEST.replace("Local", "ValidationError")),
        (CLASS.to_owned(), TEST.to_owned()),
        (
            CLASS.to_owned() + "export { ValidationError };\n",
            TEST.replace("import Local", "import { ValidationError as Local }"),
        ),
        (
            CLASS.replace("export default class", "class") + "export default ValidationError;\n",
            TEST.to_owned(),
        ),
        (
            CLASS.replace("export default class", "export class"),
            TEST.replace("import Local", "import { ValidationError as Local }"),
        ),
    ] {
        let finding = check(&class, &test)?;
        assert_eq!(finding["related_tests_total"], 1, "{test}");
        let related = &finding["related_tests"][0];
        assert_eq!(related["line"], 4);
        assert_eq!(related["relation_reason"], "direct_owner_call");
        assert_eq!(related["oracle_kind"], "exact_value");
    }
    Ok(())
}

#[test]
fn a_different_binding_cannot_stand_in_for_the_default_class() -> Result<(), Box<dyn Error>> {
    // A named import with the class's declaration name calls Other, not the default.
    let other = "class Other { static formatError() { return 'this goes here'; } }\n";
    let two_exports = format!("{CLASS}{other}export {{ Other as ValidationError }};\n");
    let named = TEST.replace("import Local", "import { ValidationError as Local }");
    let named_class =
        CLASS.replace("export default class", "export class") + other + "export default Other;\n";
    for (class, test) in [
        (two_exports.as_str(), named),
        (named_class.as_str(), TEST.to_owned()),
        (CLASS, TEST.replace("import Local", "import type Local")),
        (CLASS, TEST.replace("const str", "class Local {} const str")),
        (
            CLASS,
            TEST.replace("const str", "Local.formatError = fake; const str"),
        ),
        (
            CLASS,
            TEST.replace("Local.formatError", "obj. /* property */ Local.formatError"),
        ),
    ] {
        let finding = check(class, &test)?;
        assert_eq!(finding["related_tests_total"], 0, "{test}");
        assert_eq!(finding["classification"], "no_static_path", "{test}");
    }
    Ok(())
}

#[test]
fn spread_is_not_a_property_access() -> Result<(), Box<dyn Error>> {
    for prefix in ["...", "... "] {
        let spread = TEST
            .replace("const str = Local", &format!("const str = [{prefix}Local"))
            .replace("', {});", "', {})].join('');");
        let finding = check(CLASS, &spread)?;
        assert_eq!(finding["related_tests_total"], 1, "{spread}");
    }
    Ok(())
}

/// A spread operand is a use of the name, so a declaration in the test body
/// still hides the import. The control at the end keeps the plain spread.
#[test]
fn spread_of_a_body_local_does_not_reach_the_import() -> Result<(), Box<dyn Error>> {
    for prefix in ["...", "... "] {
        for named in [false, true] {
            let spread = TEST
                .replace("const str = Local", &format!("const str = [{prefix}Local"))
                .replace("', {});", "', {})].join('');");
            let (class, spread) = if named {
                (
                    CLASS.replace("export default class", "export class"),
                    spread.replace("import Local", "import { ValidationError as Local }"),
                )
            } else {
                (CLASS.to_owned(), spread)
            };
            let shadowed = spread.replace(
                "const str",
                "const Local = { formatError: () => 'this goes here' };\n  const str",
            );
            let finding = check(&class, &shadowed)?;
            assert_eq!(finding["related_tests_total"], 0, "{shadowed}");
            assert_eq!(finding["classification"], "no_static_path", "{shadowed}");
            let finding = check(&class, &spread)?;
            assert_eq!(finding["related_tests_total"], 1, "{spread}");
        }
    }
    Ok(())
}

#[test]
fn an_export_under_another_name_is_the_default_class() -> Result<(), Box<dyn Error>> {
    let named = TEST.replace("import Local", "import { Alias as Local }");
    let through_barrel = named.replace("../src/ValidationError", "../src/index");
    let followed = "re_export_chain_followed";
    for (test, barrel, reason) in [
        (&named, None, "direct_owner_call"),
        (
            &through_barrel,
            Some("export { Alias } from './ValidationError';\n"),
            followed,
        ),
        (
            &through_barrel,
            Some("export * from './ValidationError';\n"),
            followed,
        ),
    ] {
        let finding = check_with(&aliased(), test, barrel)?;
        assert_eq!(finding["related_tests_total"], 1, "{barrel:?}");
        assert_eq!(finding["related_tests"][0]["relation_reason"], reason);
    }
    // The class's own name, exported for another class, is not the default.
    let class = aliased()
        + "class Other { static formatError() { return 'this goes here'; } }\n\
           export { Other as ValidationError };\n";
    let other = through_barrel.replace("{ Alias as", "{ ValidationError as");
    let finding = check_with(&class, &other, Some("export * from './ValidationError';\n"))?;
    assert_eq!(finding["related_tests_total"], 0);
    assert_eq!(finding["classification"], "no_static_path");
    Ok(())
}

/// Import bindings are read-only, so a write to that spelling elsewhere in the
/// file is a write to some other binding.
#[test]
fn a_same_named_local_in_a_sibling_test_does_not_drop_the_import() -> Result<(), Box<dyn Error>> {
    let sibling =
        "\nit('counts', () => {\n  let Local = 1;\n  Local += 1;\n  expect(Local).toBe(2);\n});\n";
    for (class, test) in [
        (CLASS.to_owned(), TEST.to_owned()),
        (
            CLASS.to_owned() + "export { ValidationError };\n",
            TEST.replace("import Local", "import { ValidationError as Local }"),
        ),
    ] {
        let finding = check(&class, &(test + sibling))?;
        assert_eq!(finding["related_tests_total"], 1, "{class}");
        assert_eq!(finding["related_tests"][0]["line"], 4);
    }
    // A `require()` binding declared with `let` can be replaced.
    let replaced = TEST
        .replace(
            "import Local from '../src/ValidationError';",
            "let Local = require('../src/ValidationError').default;",
        )
        .replace("it('uses", "beforeEach(() => { Local = fake; });\nit('uses");
    let finding = check(CLASS, &replaced)?;
    assert_eq!(finding["related_tests_total"], 0);
    Ok(())
}

/// A pattern in the test body that binds the name hides the import as a plain
/// declaration does, for a default and a named import. A pattern that binds
/// another name, or sits in another test, does not.
#[test]
fn a_destructured_body_local_does_not_reach_the_import() -> Result<(), Box<dyn Error>> {
    const FAKE: &str = "{ formatError: () => 'this goes here' }";
    let named_class = CLASS.replace("export default class", "export class");
    let named_test = TEST.replace("import Local", "import { ValidationError as Local }");
    let spread = |test: &str| {
        test.replace("const str = Local", "const str = [...Local")
            .replace("', {});", "', {})].join('');")
    };
    for (class, test) in [(CLASS, TEST), (&named_class, &named_test)] {
        for pattern in [
            format!("const {{ Local }} = {{ Local: {FAKE} }};"),
            format!("const {{ other: Local }} = {{ other: {FAKE} }};"),
            format!("const [Local] = [{FAKE}];"),
            format!("const {{\n    Local = {FAKE},\n  }} = {{}};"),
            format!("const o = {{ Local: {FAKE} }}, {{ Local }} = o;"),
            format!("const {{ a: {{ b = 1, Local }} }} = {{ a: {{ Local: {FAKE} }} }};"),
            format!("const {{ ...Local }} = {FAKE};"),
        ] {
            let body = format!("{pattern}\n  const str");
            for test in [
                test.replace("const str", &body),
                spread(test).replace("const str", &body),
            ] {
                let finding = check(class, &test)?;
                assert_eq!(finding["related_tests_total"], 0, "{test}");
                assert_eq!(finding["classification"], "no_static_path", "{test}");
            }
        }
        let sibling = format!(
            "{test}\nit('counts', () => {{\n  const {{ Local }} = {{ Local: 1 }};\n  expect(Local).toBe(1);\n}});\n"
        );
        for test in [
            test.replace("const str", "const { other } = { other: 1 };\n  const str"),
            // A key and a default value mention the name without binding it.
            test.replace(
                "const str",
                "const { Local: copy } = { Local: 1 };\n  const str",
            ),
            test.replace("const str", "const { other = Local } = {};\n  const str"),
            test.replace("const str", "const [other = [Local, 1]] = [];\n  const str"),
            sibling,
        ] {
            let finding = check(class, &test)?;
            assert_eq!(finding["related_tests_total"], 1, "{test}");
        }
    }
    Ok(())
}
