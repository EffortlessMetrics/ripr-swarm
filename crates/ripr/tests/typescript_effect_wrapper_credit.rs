//! RIPR-SPEC-0243 / #23845: an exact assertion credits a changed Effect owner
//! only when the asserted value is what the owner's Effect produces.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "import { Effect } from 'effect';\nexport function value() {\n  return Effect.succeed(42);\n}\n";
const DIFF: &str = "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,4 +1,4 @@\n import { Effect } from 'effect';\n export function value() {\n-  return Effect.succeed(41);\n+  return Effect.succeed(42);\n }\n";
const IMPORT: &str = "import { Effect, pipe } from 'effect';\n";

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The verdict on the changed `value()` for one test file: `imports` stands
/// where the test brings `Effect` into scope, `body` is the test callback.
fn class_with(imports: &str, body: &str, extra: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-effect-wrapper-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","dependencies":{"effect":"4.2.1"},"devDependencies":{"vitest":"5.1.2"}}"#,
    )?;
    write_file(root, "src/value.ts", OWNER)?;
    write_file(
        root,
        "test/value.test.ts",
        &format!(
            "import {{ it, expect }} from 'vitest';\n{imports}import {{ value }} from '../src/value';\n\nit('value', {body});\n"
        ),
    )?;
    for (path, contents) in extra {
        write_file(root, path, contents)?;
    }
    write_file(root, "change.diff", DIFF)?;

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let [finding] = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?
        .as_slice()
    else {
        return Err(format!("expected one finding: {report}"));
    };
    // Fixture construction: the changed return, reached by an exact assertion.
    assert_eq!(finding["probe"]["line"], 3, "{finding}");
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "{finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

fn assert_classes(imports: &str, bodies: &[&str], expected: &str) -> Result<(), String> {
    for body in bodies {
        assert_eq!(class_with(imports, body, &[])?, expected, "{body}");
    }
    Ok(())
}

#[test]
fn the_four_reported_shapes_are_not_exposed() -> Result<(), String> {
    assert_classes(
        IMPORT,
        &[
            "() => expect(Effect.runSync(Effect.as(value(), 1))).toBe(1)",
            "() => expect(Effect.runSync(Effect.map(value(), () => 'x'))).toBe('x')",
            "() => expect(Effect.runSync(Effect.exit(value()))._tag).toBe('Success')",
            "() => expect(Effect.isEffect(value())).toBe(true)",
        ],
        "weakly_exposed",
    )
}

#[test]
fn the_run_result_itself_stays_exposed() -> Result<(), String> {
    assert_classes(
        IMPORT,
        &[
            "() => expect(Effect.runSync(value())).toBe(42)",
            "async () => { await expect(Effect.runPromise(value())).resolves.toBe(42); }",
            "async () => { expect(await Effect.runPromise(value())).toBe(42); }",
            "() => { const result = Effect.runSync(value()); expect(result).toBe(42); }",
            "() => expect(pipe(value(), Effect.runSync)).toBe(42)",
            "() => expect(value().pipe(Effect.runSync)).toBe(42)",
            // Not run, but compared as a whole with the expected Effect.
            "() => expect(value()).toEqual(Effect.succeed(42))",
            // A hidden read beside a direct one keeps the direct one's credit.
            "() => { expect(Effect.isEffect(value())).toBe(true); expect(Effect.runSync(value())).toBe(42); }",
        ],
        "exposed",
    )
}

#[test]
fn pipes_data_last_forms_and_generators_are_not_exposed() -> Result<(), String> {
    assert_classes(
        IMPORT,
        &[
            "() => expect(pipe(value(), Effect.map(() => 'x'), Effect.runSync)).toBe('x')",
            "() => expect(Effect.runSync(value().pipe(Effect.as(1)))).toBe(1)",
            "() => expect(Effect.runSync(Effect.as(1)(value()))).toBe(1)",
            "() => expect(Effect.runSync(Effect.gen(function* () { yield* value(); return 1; }))).toBe(1)",
            "() => { const { as } = Effect; expect(Effect.runSync(as(value(), 1))).toBe(1); }",
            "async () => { await expect(Effect.runPromise(Effect.as(value(), 1))).resolves.toBe(1); }",
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_local_or_a_member_read_of_the_result_is_not_exposed() -> Result<(), String> {
    assert_classes(
        IMPORT,
        &[
            "() => { const result = Effect.runSync(Effect.as(value(), 1)); expect(result).toBe(1); }",
            "() => expect(Effect.runSync(value()).constructor).toBe(Number)",
        ],
        "weakly_exposed",
    )
}

#[test]
fn effect_is_resolved_through_aliases_namespaces_and_re_exports() -> Result<(), String> {
    assert_classes(
        "import { Effect as E } from 'effect';\n",
        &["() => expect(E.runSync(E.as(value(), 1))).toBe(1)"],
        "weakly_exposed",
    )?;
    assert_classes(
        "import { Effect as E } from 'effect';\n",
        &["() => expect(E.runSync(value())).toBe(42)"],
        "exposed",
    )?;
    let wrapped = "() => expect(Effect.runSync(Effect.as(value(), 1))).toBe(1)";
    assert_classes(
        "import * as Effect from 'effect/Effect';\n",
        &[wrapped],
        "weakly_exposed",
    )?;
    assert_classes(
        "import * as Fx from 'effect';\n",
        &["() => expect(Fx.Effect.runSync(Fx.Effect.as(value(), 1))).toBe(1)"],
        "weakly_exposed",
    )?;
    let prelude = [("test/prelude.ts", "export { Effect } from 'effect';\n")];
    let imports = "import { Effect } from './prelude';\n";
    assert_eq!(class_with(imports, wrapped, &prelude)?, "weakly_exposed");
    assert_eq!(
        class_with(
            imports,
            "() => expect(Effect.runSync(value())).toBe(42)",
            &prelude
        )?,
        "exposed"
    );
    // An `Effect` whose import cannot be resolved earns no credit.
    assert_classes(
        "import { Effect } from '@app/prelude';\n",
        &[wrapped],
        "weakly_exposed",
    )
}

#[test]
fn an_unrelated_object_called_effect_keeps_its_reading() -> Result<(), String> {
    let wrapped = "() => expect(Effect.runSync(Effect.as(value(), 1))).toBe(1)";
    let object = "const Effect = { as: (a: any, b: any) => a, runSync: (a: any) => a };\n";
    assert_classes(object, &[wrapped], "exposed")?;
    let fake = [(
        "test/fake.ts",
        "export const Effect = { as: (a: any, b: any) => a, runSync: (a: any) => a };\n",
    )];
    assert_eq!(
        class_with("import { Effect } from './fake';\n", wrapped, &fake)?,
        "exposed"
    );
    Ok(())
}
