//! RIPR-SPEC-0243 / #23845: an exact assertion credits a changed Effect owner
//! only when the asserted value is what the owner's Effect produces.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "import { Effect } from 'effect';\nexport function value() {\n  return Effect.succeed(42);\n}\n";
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

/// The changed owner: its module after the change, and the changed line
/// before and after.
struct Owner<'a> {
    source: &'a str,
    old: &'a str,
    new: &'a str,
}

const EFFECT_OWNER: Owner<'static> = Owner {
    source: OWNER,
    old: "  return Effect.succeed(41);",
    new: "  return Effect.succeed(42);",
};

fn diff_of(owner: &Owner<'_>) -> Result<(usize, String), String> {
    let lines: Vec<&str> = owner.source.lines().collect();
    let at = lines
        .iter()
        .position(|line| *line == owner.new)
        .ok_or("the changed line is in the source")?;
    let mut diff = format!(
        "diff --git a/src/value.ts b/src/value.ts\n--- a/src/value.ts\n+++ b/src/value.ts\n@@ -1,{0} +1,{0} @@\n",
        lines.len()
    );
    for (index, line) in lines.iter().enumerate() {
        if index == at {
            diff.push_str(&format!("-{}\n+{line}\n", owner.old));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    Ok((at + 1, diff))
}

/// The verdict on the changed owner for the given test files.
fn class_of(owner: &Owner<'_>, files: &[(&str, String)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-effect-wrapper-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (line, diff) = diff_of(owner)?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","dependencies":{"effect":"3.22.6"},"devDependencies":{"vitest":"5.1.2"}}"#,
    )?;
    write_file(root, "src/value.ts", owner.source)?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(root, "change.diff", &diff)?;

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
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    let finding = findings
        .iter()
        .find(|finding| finding["probe"]["line"] == line)
        .ok_or_else(|| format!("no finding on line {line}: {report}"))?;
    // Fixture construction: a related test holds a strong assertion.
    assert!(
        finding["related_tests"]
            .as_array()
            .is_some_and(|tests| tests.iter().any(|test| test["oracle_strength"] == "strong")),
        "{finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

/// One test file: `imports` stands where the test brings `Effect` into scope.
fn test_file(imports: &str, body: &str) -> (&'static str, String) {
    (
        "test/value.test.ts",
        format!(
            "import {{ it, expect }} from 'vitest';\n{imports}import {{ value }} from '../src/value';\n\nit('value', {body});\n"
        ),
    )
}

fn class_with(imports: &str, body: &str, extra: &[(&'static str, &str)]) -> Result<String, String> {
    let mut files = vec![test_file(imports, body)];
    files.extend(
        extra
            .iter()
            .map(|(path, contents)| (*path, (*contents).to_string())),
    );
    class_of(&EFFECT_OWNER, &files)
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
fn a_wrapped_value_kept_in_a_local_is_not_exposed() -> Result<(), String> {
    assert_classes(
        IMPORT,
        &[
            "() => { const result = Effect.runSync(Effect.as(value(), 1)); expect(result).toBe(1); }",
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

/// The imports the allowlist and outcome bodies use.
const MODULES: &str =
    "import { Effect, Either, Exit, Option, Layer, Context, Schedule, pipe } from 'effect';\n";

#[test]
fn functions_that_keep_the_success_value_keep_its_credit() -> Result<(), String> {
    let run = |wrapped: &str| format!("() => expect(Effect.runSync({wrapped})).toBe(42)");
    let bodies: Vec<String> = [
        "Effect.provide(value(), Layer.empty)",
        "value().pipe(Effect.provide(Layer.empty))",
        "value().pipe(Effect.provideService(Context.GenericTag('s'), 1))",
        "Effect.provideServiceEffect(value(), Context.GenericTag('s'), Effect.succeed(1))",
        "value().pipe(Effect.withSpan('x'))",
        "Effect.annotateLogs(value(), 'k', 'v')",
        "pipe(value(), Effect.annotateSpans('k', 'v'))",
        "Effect.scoped(value())",
        "value().pipe(Effect.scoped)",
        "Effect.tap(value(), () => Effect.void)",
        "Effect.tap(() => Effect.void)(value())",
        "value().pipe(Effect.tapError(() => Effect.void))",
        "value().pipe(Effect.tapBoth({ onFailure: () => Effect.void, onSuccess: () => Effect.void }))",
        "Effect.ensuring(value(), Effect.void)",
        "value().pipe(Effect.onExit(() => Effect.void))",
        "Effect.zipLeft(value(), Effect.void)",
        "value().pipe(Effect.timeout('1 second'))",
        "Effect.retry(value(), Schedule.once)",
        "Effect.orDie(value())",
    ]
    .iter()
    .map(|wrapped| run(wrapped))
    .collect();
    for body in &bodies {
        assert_eq!(class_with(MODULES, body, &[])?, "exposed", "{body}");
    }
    // A layer kept in a local is a stage like the call that built it.
    assert_classes(
        MODULES,
        &[
            "() => { const live = Effect.provide(Layer.empty); expect(Effect.runSync(value().pipe(live))).toBe(42); }",
        ],
        "exposed",
    )
}

#[test]
fn the_owner_in_another_argument_of_a_keeping_function_is_hidden() -> Result<(), String> {
    assert_classes(
        MODULES,
        &[
            "() => expect(Effect.runSync(Effect.tap(Effect.succeed(1), () => value()))).toBe(1)",
            "() => expect(Effect.runSync(Effect.zipLeft(Effect.succeed(1), value()))).toBe(1)",
            "() => expect(Effect.runSync(Effect.ensuring(Effect.succeed(1), value()))).toBe(1)",
            "() => expect(Effect.runSync(Effect.succeed(1).pipe(Effect.zipLeft(value())))).toBe(1)",
            "() => expect(Effect.runSync(Effect.zipLeft(value())(Effect.succeed(1)))).toBe(1)",
        ],
        "weakly_exposed",
    )
}

#[test]
fn an_outcome_is_credited_whole_or_by_payload_and_not_by_its_tag() -> Result<(), String> {
    assert_classes(
        MODULES,
        &[
            "async () => { expect(await Effect.runPromiseExit(value())).toEqual(Exit.succeed(42)); }",
            "() => expect(Effect.runSyncExit(value())).toEqual(Exit.succeed(42))",
            "() => expect(Effect.runSync(Effect.exit(value()))).toEqual(Exit.succeed(42))",
            "() => expect(Effect.runSync(Effect.either(value()))).toEqual(Either.right(42))",
            "() => expect(Effect.runSync(value().pipe(Effect.option))).toEqual(Option.some(42))",
            "() => expect(Effect.runSyncExit(value()).value).toBe(42)",
        ],
        "exposed",
    )?;
    assert_classes(
        MODULES,
        &[
            "() => expect(Effect.runSyncExit(value())._tag).toBe('Success')",
            "() => expect(Effect.runSyncExit(value())['_tag']).toBe('Success')",
            "() => expect(Exit.isSuccess(Effect.runSyncExit(value()))).toBe(true)",
            "() => expect(Either.isLeft(Effect.runSync(Effect.either(value())))).toBe(false)",
            "() => expect(Option.isSome(Effect.runSync(Effect.option(value())))).toBe(true)",
            "() => { const { _tag } = Effect.runSync(Effect.exit(value())); expect(_tag).toBe('Success'); }",
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_field_of_a_plain_run_result_keeps_its_credit() -> Result<(), String> {
    let owner = Owner {
        source: "import { Effect } from 'effect';\nexport function value() {\n  return Effect.succeed({ retries: 42 });\n}\n",
        old: "  return Effect.succeed({ retries: 41 });",
        new: "  return Effect.succeed({ retries: 42 });",
    };
    let body = "() => expect(Effect.runSync(value()).retries).toBe(42)";
    assert_eq!(class_of(&owner, &[test_file(IMPORT, body)])?, "exposed");
    Ok(())
}

#[test]
fn other_modules_of_the_package_keep_their_reading() -> Result<(), String> {
    // The returned value is not readable, so only the module rule decides.
    let owner = Owner {
        source: "export function value() {\n  return Math.max(0, 42);\n}\n",
        old: "  return Math.max(0, 41);",
        new: "  return Math.max(0, 42);",
    };
    let imports = "import { Chunk, Equal, Schema } from 'effect';\n";
    for body in [
        "() => expect(Chunk.toArray(Chunk.fromIterable([value()]))).toEqual([42])",
        "() => expect(Schema.decodeSync(Schema.Number)(value())).toBe(42)",
        "() => expect(Equal.equals(value(), 42)).toBe(true)",
    ] {
        assert_eq!(
            class_of(&owner, &[test_file(imports, body)])?,
            "exposed",
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn an_owner_that_returns_no_effect_keeps_its_reading() -> Result<(), String> {
    let owner = Owner {
        source: "export function value() {\n  return 42;\n}\n",
        old: "  return 41;",
        new: "  return 42;",
    };
    let body = "() => expect(Effect.runSync(Effect.succeed(value()))).toBe(42)";
    assert_eq!(class_of(&owner, &[test_file(IMPORT, body)])?, "exposed");
    Ok(())
}

#[test]
fn a_second_file_without_an_effect_import_does_not_restore_the_credit() -> Result<(), String> {
    let wrapped = "() => expect(Effect.runSync(Effect.as(value(), 1))).toBe(1)";
    let other = "import { it, expect } from 'vitest';\nimport { value } from '../src/value';\n\nit('other', () => { const n = 1; value(); expect(n).toBe(1); });\n";
    assert_eq!(
        class_with(IMPORT, wrapped, &[("test/other.test.ts", other)])?,
        "weakly_exposed"
    );
    // A read of the owner in that file is still a read.
    let direct = "import { it, expect } from 'vitest';\nimport { value } from '../src/value';\n\nit('other', () => { expect(value()).toEqual({}); });\n";
    assert_eq!(
        class_with(IMPORT, wrapped, &[("test/other.test.ts", direct)])?,
        "exposed"
    );
    Ok(())
}

#[test]
fn wrappers_declared_in_the_test_file_or_body_are_followed() -> Result<(), String> {
    assert_classes(
        IMPORT,
        &[
            "() => { const drop = (e: any) => Effect.as(e, 1); expect(Effect.runSync(drop(value()))).toBe(1); }",
            "() => { const w = { as: Effect.as }; expect(Effect.runSync(w.as(value(), 1))).toBe(1); }",
            "() => expect(Effect.runSync(Effect['as'](value(), 1))).toBe(1)",
        ],
        "weakly_exposed",
    )?;
    for declarations in [
        "const Fx = Effect;\n",
        "const drop = (e: any) => Effect.as(e, 1);\nconst Fx = { runSync: (e: any) => Effect.runSync(drop(e)), as: (e: any, _: any) => e };\n",
        "function drop(e: any) { return Effect.as(e, 1); }\nconst Fx = { runSync: (e: any) => Effect.runSync(drop(e)), as: (e: any, _: any) => e };\n",
    ] {
        let imports = format!("{IMPORT}{declarations}");
        assert_eq!(
            class_with(
                &imports,
                "() => expect(Fx.runSync(Fx.as(value(), 1))).toBe(1)",
                &[]
            )?,
            "weakly_exposed",
            "{declarations}"
        );
    }
    assert_classes(
        "",
        &[
            "async () => { const { Effect } = await import('effect'); expect(Effect.runSync(Effect.as(value(), 1))).toBe(1); }",
        ],
        "weakly_exposed",
    )?;
    // A helper that only runs the program keeps the credit.
    assert_classes(
        "import { Effect } from 'effect';\nconst run = (e: any) => Effect.runSync(e);\n",
        &["() => expect(run(value())).toBe(42)"],
        "exposed",
    )
}

#[test]
fn barrels_are_followed_to_the_package() -> Result<(), String> {
    let wrapped = "() => expect(Effect.runSync(Effect.as(value(), 1))).toBe(1)";
    let named = "import { Effect } from './prelude';\n";
    for prelude in [
        "export * from 'effect';\n",
        "export * as Effect from 'effect/Effect';\n",
        "import { Effect } from 'effect';\nexport { Effect };\n",
        "export * from './inner';\n",
    ] {
        let files = [
            ("test/prelude.ts", prelude),
            ("test/inner.ts", "export { Effect } from './deeper';\n"),
            ("test/deeper.ts", "export { Effect } from 'effect';\n"),
        ];
        assert_eq!(
            class_with(named, wrapped, &files)?,
            "weakly_exposed",
            "{prelude}"
        );
    }
    // Two hops that end in the module's own object are followed to it.
    let own = [
        ("test/prelude.ts", "export { Effect } from './inner';\n"),
        ("test/inner.ts", "export { Effect } from './deeper';\n"),
        (
            "test/deeper.ts",
            "export const Effect = { as: (a: any, b: any) => a, runSync: (a: any) => a };\n",
        ),
    ];
    assert_eq!(class_with(named, wrapped, &own)?, "exposed");
    let default = [(
        "test/prelude.ts",
        "import { Effect } from 'effect';\nexport default Effect;\n",
    )];
    assert_eq!(
        class_with("import Effect from './prelude';\n", wrapped, &default)?,
        "weakly_exposed"
    );
    let namespace = [("test/prelude.ts", "export { Effect } from 'effect';\n")];
    assert_eq!(
        class_with(
            "import * as P from './prelude';\n",
            "() => expect(P.Effect.runSync(P.Effect.as(value(), 1))).toBe(1)",
            &namespace
        )?,
        "weakly_exposed"
    );
    Ok(())
}

#[test]
fn the_owner_under_another_local_name_is_followed() -> Result<(), String> {
    let renamed = (
        "test/value.test.ts",
        "import { it, expect } from 'vitest';\nimport { Effect } from 'effect';\nimport { value as v } from '../src/value';\n\nit('value', () => expect(Effect.runSync(Effect.as(v(), 1))).toBe(1));\n".to_string(),
    );
    assert_eq!(class_of(&EFFECT_OWNER, &[renamed])?, "weakly_exposed");
    let owner = Owner {
        source: "import { Effect } from 'effect';\nexport default function value() {\n  return Effect.succeed(42);\n}\n",
        old: "  return Effect.succeed(41);",
        new: "  return Effect.succeed(42);",
    };
    let default = (
        "test/value.test.ts",
        "import { it, expect } from 'vitest';\nimport { Effect } from 'effect';\nimport v from '../src/value';\n\nit('value', () => expect(Effect.runSync(Effect.as(v(), 1))).toBe(1));\n".to_string(),
    );
    assert_eq!(class_of(&owner, &[default])?, "weakly_exposed");
    Ok(())
}

#[test]
fn a_weak_direct_read_does_not_restore_the_credit() -> Result<(), String> {
    assert_classes(
        IMPORT,
        &[
            "() => { expect(value()).toBeDefined(); expect(Effect.runSync(Effect.as(value(), 1))).toBe(1); }",
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_side_channel_assertion_still_observes_a_changed_effect() -> Result<(), String> {
    let owner = Owner {
        source: "import { Effect } from 'effect';\nexport const log: string[] = [];\nexport function value() {\n  log.push('b');\n  return Effect.succeed(1);\n}\n",
        old: "  log.push('a');",
        new: "  log.push('b');",
    };
    let test = (
        "test/value.test.ts",
        "import { it, expect } from 'vitest';\nimport { Effect } from 'effect';\nimport { value, log } from '../src/value';\n\nit('value', () => { expect(Effect.runSync(Effect.as(value(), 2))).toBe(2); expect(log).toEqual(['b']); });\n".to_string(),
    );
    assert_eq!(class_of(&owner, &[test])?, "exposed");
    Ok(())
}
