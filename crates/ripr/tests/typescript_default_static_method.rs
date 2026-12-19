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

fn check(class: &str, test: &str) -> Result<Value, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(root.join("src/ValidationError.ts"), class)?;
    fs::write(root.join("test/ValidationError.test.ts"), test)?;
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
