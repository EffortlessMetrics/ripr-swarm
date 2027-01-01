//! #17986: a test file the project's Vitest or Jest config leaves out never
//! runs, so its tests earn no credit.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

const OWNER: &str = "export function price(qty: number): number {\n  return qty * 6;\n}\n";

const DIFF: &str = "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n export function price(qty: number): number {\n-  return qty * 5;\n+  return qty * 6;\n }\n";

const MANIFEST: &str = r#"{"name":"probe","type":"module","scripts":{"test":"vitest run"}}"#;

const VITEST: &str = "import { it, expect } from \"vitest\";\n";

/// What `ripr check` reads for the changed return.
struct Reading {
    class: String,
    names_selection: bool,
}

/// One project. `files` are (path, text) pairs written beside the owner
/// `src/m.ts`; the pinning test is written to `test_file` under `header`.
fn read(files: &[(&str, &str)], test_file: &str, header: &str) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-vitest-config-selection-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", OWNER)?;
    for (path, text) in files {
        write_file(root, path, text)?;
    }
    let depth = test_file.matches('/').count();
    let owner = if depth == 0 {
        "./src/m".to_string()
    } else {
        format!("{}src/m", "../".repeat(depth))
    };
    write_file(
        root,
        test_file,
        &format!(
            "{header}import {{ price }} from \"{owner}\";\nit(\"p\", () => {{\n  expect(price(2)).toBe(10);\n}});\n"
        ),
    )?;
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
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed line: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the changed statement is the return on line 2,
    // and the pinning test is related to it.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    assert!(finding.to_string().contains(test_file), "{finding}");
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("missing class: {finding}"))?;
    Ok(Reading {
        class: class.to_string(),
        names_selection: finding
            .to_string()
            .contains("config runs, so its tests do not run"),
    })
}

fn config(test: &str) -> String {
    format!("export default {{ test: {test} }};\n")
}

#[test]
fn a_file_the_config_leaves_out_earns_no_credit() -> Result<(), String> {
    for (config_file, test, test_file) in [
        (
            "vitest.config.ts",
            r#"{ exclude: ["test/m.test.ts", "**/node_modules/**"] }"#,
            "test/m.test.ts",
        ),
        (
            "vitest.config.ts",
            r#"{ exclude: ["**/m.test.ts"] }"#,
            "test/m.test.ts",
        ),
        (
            "vitest.config.mts",
            r#"{ include: ["unit/**/*.test.ts"] }"#,
            "test/m.test.ts",
        ),
        (
            "vite.config.ts",
            r#"{ include: ["**/*.{test,spec}.ts"], exclude: ["test/**"] }"#,
            "test/m.spec.ts",
        ),
        // Vitest's default include does not name a plain file under `test/`.
        ("vitest.config.ts", "{ globals: false }", "test/m.ts"),
        ("vitest.config.ts", "{ globals: false }", "__tests__/m.ts"),
    ] {
        let reading = read(
            &[("package.json", MANIFEST), (config_file, &config(test))],
            test_file,
            VITEST,
        )?;
        assert_ne!(reading.class, "exposed", "{config_file} {test} {test_file}");
        assert!(
            reading.names_selection,
            "{config_file} {test} {test_file}: {}",
            reading.class
        );
    }
    // The `defineConfig` spelling reads the same.
    let reading = read(
        &[
            ("package.json", MANIFEST),
            (
                "vitest.config.ts",
                "import { defineConfig } from \"vitest/config\";\nexport default defineConfig({ test: { exclude: [\"test/m.test.ts\"] } });\n",
            ),
        ],
        "test/m.test.ts",
        VITEST,
    )?;
    assert_ne!(reading.class, "exposed");
    assert!(reading.names_selection);
    Ok(())
}

#[test]
fn a_file_the_config_runs_keeps_its_credit() -> Result<(), String> {
    for (test, test_file) in [
        (r#"{ exclude: ["test/other.test.ts"] }"#, "test/m.test.ts"),
        (r#"{ exclude: ["m.test.ts"] }"#, "test/m.test.ts"),
        (r#"{ include: ["test/**/*.test.ts"] }"#, "test/m.test.ts"),
        (
            r#"{ include: ["**/*.{test,spec}.ts"], exclude: ["e2e/**"] }"#,
            "test/m.spec.ts",
        ),
        ("{ globals: false }", "test/m.test.ts"),
    ] {
        let reading = read(
            &[
                ("package.json", MANIFEST),
                ("vitest.config.ts", &config(test)),
            ],
            test_file,
            VITEST,
        )?;
        assert_eq!(reading.class, "exposed", "{test} {test_file}");
        assert!(!reading.names_selection, "{test} {test_file}");
    }
    Ok(())
}

#[test]
fn a_config_or_command_this_rule_does_not_read_keeps_the_reading() -> Result<(), String> {
    let exclude = config(r#"{ exclude: ["test/m.test.ts"] }"#);
    let cases: Vec<(&str, Vec<(&str, String)>)> = vec![
        ("no config", vec![("package.json", MANIFEST.to_string())]),
        (
            "a spread",
            vec![(
                "vitest.config.ts",
                "const base = {};\nexport default { ...base, test: { exclude: [\"test/m.test.ts\"] } };\n".to_string(),
            )],
        ),
        (
            "mergeConfig",
            vec![(
                "vitest.config.ts",
                "import { mergeConfig } from \"vitest/config\";\nexport default mergeConfig({}, { test: { exclude: [\"test/m.test.ts\"] } });\n".to_string(),
            )],
        ),
        (
            "a function config",
            vec![(
                "vitest.config.ts",
                "export default () => ({ test: { exclude: [\"test/m.test.ts\"] } });\n".to_string(),
            )],
        ),
        (
            "projects",
            vec![(
                "vitest.config.ts",
                config(r#"{ projects: ["packages/*"], exclude: ["test/m.test.ts"] }"#),
            )],
        ),
        (
            "a moved root",
            vec![(
                "vitest.config.ts",
                config(r#"{ root: "app", exclude: ["test/m.test.ts"] }"#),
            )],
        ),
        (
            "a negated pattern",
            vec![(
                "vitest.config.ts",
                config(r#"{ exclude: ["test/**", "!test/m.test.ts"] }"#),
            )],
        ),
        (
            "a non-literal entry",
            vec![(
                "vitest.config.ts",
                config(r#"{ exclude: [process.env.SKIP ?? "test/m.test.ts"] }"#),
            )],
        ),
        (
            "a script with a file filter",
            vec![
                ("vitest.config.ts", exclude.clone()),
                (
                    "package.json",
                    r#"{"scripts":{"test":"vitest run test/m.test.ts"}}"#.to_string(),
                ),
            ],
        ),
        (
            "a script that names another config",
            vec![
                ("vitest.config.ts", exclude.clone()),
                (
                    "package.json",
                    r#"{"scripts":{"test":"vitest run","all":"vitest run --config all.config.ts"}}"#
                        .to_string(),
                ),
            ],
        ),
        (
            "a script that changes directory first",
            vec![
                ("vitest.config.ts", exclude.clone()),
                (
                    "package.json",
                    r#"{"scripts":{"test":"cd app && vitest run"}}"#.to_string(),
                ),
            ],
        ),
        (
            "no script that runs vitest",
            vec![
                ("vitest.config.ts", exclude.clone()),
                ("package.json", r#"{"scripts":{"lint":"eslint ."}}"#.to_string()),
            ],
        ),
        (
            "a second config file",
            vec![
                ("vitest.config.ts", exclude.clone()),
                ("vitest.e2e.config.ts", config("{}")),
            ],
        ),
        (
            "a workspace file",
            vec![
                ("vitest.config.ts", exclude.clone()),
                ("vitest.workspace.ts", "export default [\".\"];\n".to_string()),
            ],
        ),
        (
            "a selected file that loads the excluded one",
            vec![
                ("vitest.config.ts", exclude.clone()),
                ("test/all.test.ts", "import \"./m.test\";\n".to_string()),
            ],
        ),
    ];
    for (why, files) in cases {
        // The plain script beside the config is always present, so each
        // case is refused for the reason it names and not for a missing
        // script.
        let mut files: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (*path, text.as_str()))
            .collect();
        if !files.iter().any(|(path, _)| *path == "package.json") {
            files.push(("package.json", MANIFEST));
        }
        let reading = read(&files, "test/m.test.ts", VITEST)?;
        assert_eq!(reading.class, "exposed", "{why}");
        assert!(!reading.names_selection, "{why}");
    }
    // A file that does not import `vitest` may be run by another command.
    let reading = read(
        &[("package.json", MANIFEST), ("vitest.config.ts", &exclude)],
        "test/m.test.ts",
        "",
    )?;
    assert!(!reading.names_selection);
    Ok(())
}

/// A second, selected test that only calls the owner must not lend the
/// excluded file's assertion.
#[test]
fn a_selected_smoke_test_does_not_lend_the_excluded_assertion() -> Result<(), String> {
    let reading = read(
        &[
            ("package.json", MANIFEST),
            (
                "vitest.config.ts",
                &config(r#"{ exclude: ["test/m.test.ts"] }"#),
            ),
            (
                "test/smoke.test.ts",
                "import { it } from \"vitest\";\nimport { price } from \"../src/m\";\nit(\"runs\", () => {\n  price(2);\n});\n",
            ),
        ],
        "test/m.test.ts",
        VITEST,
    )?;
    assert_ne!(reading.class, "exposed");
    Ok(())
}

/// Vitest's root is the directory it is started in, and it looks for its
/// config from there upward. A script above a nested config never reads it;
/// a script below a config reads its patterns relative to another directory
/// (review on #20223).
#[test]
fn only_a_script_beside_the_config_withdraws() -> Result<(), String> {
    let nested = config(r#"{ exclude: ["test/m.test.ts"] }"#);
    let rooted = config(r#"{ exclude: ["packages/a/test/m.test.ts"] }"#);
    let test_file = "packages/a/test/m.test.ts";
    for (why, files, withdrawn) in [
        (
            "script beside a nested config",
            vec![
                ("packages/a/vitest.config.ts", nested.as_str()),
                ("packages/a/package.json", MANIFEST),
            ],
            true,
        ),
        (
            "script above a nested config",
            vec![
                ("packages/a/vitest.config.ts", nested.as_str()),
                ("package.json", MANIFEST),
            ],
            false,
        ),
        (
            "scripts beside and above a nested config",
            vec![
                ("packages/a/vitest.config.ts", nested.as_str()),
                ("packages/a/package.json", MANIFEST),
                ("package.json", MANIFEST),
            ],
            false,
        ),
        (
            "script beside a root config",
            vec![
                ("vitest.config.ts", rooted.as_str()),
                ("package.json", MANIFEST),
            ],
            true,
        ),
        (
            "script below a root config",
            vec![
                ("vitest.config.ts", rooted.as_str()),
                ("packages/a/package.json", MANIFEST),
            ],
            false,
        ),
        (
            "scripts beside and below a root config",
            vec![
                ("vitest.config.ts", rooted.as_str()),
                ("package.json", MANIFEST),
                ("packages/a/package.json", MANIFEST),
            ],
            false,
        ),
    ] {
        let reading = read(&files, test_file, VITEST)?;
        assert_eq!(reading.names_selection, withdrawn, "{why}");
        assert_eq!(
            reading.class != "exposed",
            withdrawn,
            "{why}: {}",
            reading.class
        );
    }
    Ok(())
}

/// #17986 slice four: a file that uses Vitest's globals imports no runner
/// module. It is weighed only under a literal `globals: true`.
#[test]
fn a_globals_file_the_config_leaves_out_earns_no_credit() -> Result<(), String> {
    for (test, test_file) in [
        (
            r#"{ globals: true, exclude: ["test/m.test.ts"] }"#,
            "test/m.test.ts",
        ),
        (
            r#"{ globals: true, include: ["test/**/*.spec.ts"] }"#,
            "test/m.test.ts",
        ),
        // Vitest's default include does not name this file.
        ("{ globals: true }", "test/m.ts"),
    ] {
        let reading = read(
            &[
                ("package.json", MANIFEST),
                ("vitest.config.ts", &config(test)),
            ],
            test_file,
            "",
        )?;
        assert_ne!(reading.class, "exposed", "{test} {test_file}");
        assert!(reading.names_selection, "{test} {test_file}");
    }
    // The control: the same globals file where the config runs it.
    let selected = read(
        &[
            ("package.json", MANIFEST),
            (
                "vitest.config.ts",
                &config(r#"{ globals: true, exclude: ["test/other.test.ts"] }"#),
            ),
        ],
        "test/m.test.ts",
        "",
    )?;
    assert_eq!(selected.class, "exposed");
    assert!(!selected.names_selection);
    Ok(())
}

/// Another runner may run a file Vitest leaves out, and without literal
/// `globals: true` Vitest is not known to be the runner of the file.
#[test]
fn a_globals_file_another_runner_may_run_keeps_the_reading() -> Result<(), String> {
    let excluded = config(r#"{ globals: true, exclude: ["test/m.test.ts"] }"#);
    for (why, manifest, config_text, header) in [
        (
            "another runner in a script",
            r#"{"name":"probe","type":"module","scripts":{"test":"vitest run","legacy":"jest"}}"#,
            excluded.as_str(),
            "",
        ),
        (
            "another runner in devDependencies",
            r#"{"name":"probe","type":"module","scripts":{"test":"vitest run"},"devDependencies":{"jest":"^29.0.0"}}"#,
            excluded.as_str(),
            "",
        ),
        (
            "a runner config key",
            r#"{"name":"probe","type":"module","scripts":{"test":"vitest run"},"jest":{}}"#,
            excluded.as_str(),
            "",
        ),
        (
            "no globals key",
            MANIFEST,
            r#"export default { test: { exclude: ["test/m.test.ts"] } };"#,
            "",
        ),
        (
            "globals off",
            MANIFEST,
            r#"export default { test: { globals: false, exclude: ["test/m.test.ts"] } };"#,
            "",
        ),
        (
            "the file loads another runner",
            MANIFEST,
            excluded.as_str(),
            "import { it, expect } from \"@jest/globals\";\n",
        ),
    ] {
        let reading = read(
            &[
                ("package.json", manifest),
                ("vitest.config.ts", config_text),
            ],
            "test/m.test.ts",
            header,
        )?;
        assert_eq!(reading.class, "exposed", "{why}");
        assert!(!reading.names_selection, "{why}");
    }
    Ok(())
}

/// The other runner may be named only by its own configuration file (it is
/// installed further up), by a wrapper, or by the path a script runs.
#[test]
fn a_globals_file_a_runner_outside_the_manifest_names_may_run_keeps_the_reading()
-> Result<(), String> {
    let excluded = config(r#"{ globals: true, exclude: ["test/m.test.ts"] }"#);
    let read_with = |manifest: &str, extra: Option<&str>| {
        let mut files = vec![
            ("package.json", manifest),
            ("vitest.config.ts", excluded.as_str()),
        ];
        files.extend(extra.map(|name| (name, "")));
        read(&files, "test/m.test.ts", "")
    };
    for name in [
        "jest.config.js",
        "jest.config.ts",
        ".mocharc.json",
        "karma.conf.js",
        "bunfig.toml",
        "deno.json",
        "test/jest.config.js",
    ] {
        let reading = read_with(MANIFEST, Some(name))?;
        assert_eq!(reading.class, "exposed", "{name}");
        assert!(!reading.names_selection, "{name}");
    }
    for script in ["react-scripts test", "ng test", "node test/m.test.js"] {
        let manifest = format!(
            r#"{{"name":"probe","type":"module","scripts":{{"test":"vitest run","unit":"{script}"}}}}"#
        );
        let reading = read_with(&manifest, None)?;
        assert_eq!(reading.class, "exposed", "{script}");
        assert!(!reading.names_selection, "{script}");
    }
    // Controls: a file and a script that name no runner change nothing.
    let manifest =
        r#"{"name":"probe","type":"module","scripts":{"test":"vitest run","ci":"npm run test"}}"#;
    for reading in [
        read_with(MANIFEST, Some("eslint.config.js"))?,
        read_with(manifest, None)?,
    ] {
        assert_ne!(reading.class, "exposed");
        assert!(reading.names_selection);
    }
    Ok(())
}

/// A `globals` value static analysis cannot read leaves the file patterns
/// standing for a file that imports `vitest`.
#[test]
fn unreadable_globals_do_not_restore_credit_to_a_vitest_file() -> Result<(), String> {
    for (label, config_text) in [
        ("literal", config(r#"{ globals: true, include: ["unit/**/*.test.ts"] }"#)),
        (
            "shorthand",
            "import { globals } from \"./settings\";\nexport default { test: { globals, include: [\"unit/**/*.test.ts\"] } };\n"
                .to_string(),
        ),
        (
            "doubled",
            config(r#"{ globals: true, globals: true, include: ["unit/**/*.test.ts"] }"#),
        ),
    ] {
        let reading = read(
            &[
                ("package.json", MANIFEST),
                ("settings.ts", "export const globals = true;\n"),
                ("vitest.config.ts", &config_text),
            ],
            "test/m.test.ts",
            "import { it, expect } from \"vitest\";\n",
        )?;
        assert_ne!(reading.class, "exposed", "{label}");
        assert!(reading.names_selection, "{label}");
    }
    Ok(())
}

/// The npm package `test` runs its own files, whatever Vitest leaves out.
#[test]
fn a_file_the_npm_test_package_runs_keeps_the_reading() -> Result<(), String> {
    let excluded = config(r#"{ globals: true, exclude: ["test/m.test.ts"] }"#);
    let with_package = r#"{"name":"probe","type":"module","scripts":{"test":"vitest run"},"devDependencies":{"test":"^3.3.0","vitest":"^3.0.0"}}"#;
    for (label, manifest, header) in [
        ("import", MANIFEST, "import it from \"test\";\n"),
        ("named", MANIFEST, "import { test as it } from \"test\";\n"),
        ("dependency", with_package, ""),
    ] {
        let reading = read(
            &[("package.json", manifest), ("vitest.config.ts", &excluded)],
            "test/m.test.ts",
            header,
        )?;
        assert_eq!(reading.class, "exposed", "{label}");
        assert!(!reading.names_selection, "{label}");
    }
    Ok(())
}

fn jest_manifest(config: &str) -> String {
    format!(
        r#"{{"name":"probe","scripts":{{"test":"jest"}},"devDependencies":{{"jest":"^30","ts-jest":"^29"}}{config}}}"#
    )
}

const JEST_GLOBALS: &str = "import { it, expect } from \"@jest/globals\";\n";

#[test]
fn a_file_the_jest_config_leaves_out_earns_no_credit() -> Result<(), String> {
    for header in ["", JEST_GLOBALS] {
        for (config, test_file) in [
            (
                r#","jest":{"testMatch":["<rootDir>/unit/**/*.test.ts"]}"#,
                "test/m.test.ts",
            ),
            (
                r#","jest":{"testPathIgnorePatterns":["/node_modules/","/test/"]}"#,
                "test/m.test.ts",
            ),
            (
                r#","jest":{"modulePathIgnorePatterns":["<rootDir>/test/"]}"#,
                "test/m.test.ts",
            ),
            (
                r#","jest":{"preset":"ts-jest","roots":["<rootDir>/src","<rootDir>/unit"]}"#,
                "test/m.test.ts",
            ),
            // Jest's defaults need `__tests__` or a `.test` / `.spec` name.
            ("", "test/m.ts"),
        ] {
            let manifest = jest_manifest(config);
            let reading = read(&[("package.json", &manifest)], test_file, header)?;
            assert_eq!(reading.class, "static_unknown", "{config} {header}");
            assert!(reading.names_selection, "{config} {header}");
        }
        let reading = read(
            &[
                ("package.json", &jest_manifest("")),
                (
                    "jest.config.js",
                    "module.exports = { testPathIgnorePatterns: ['/test/'] };\n",
                ),
            ],
            "test/m.test.ts",
            header,
        )?;
        assert_eq!(reading.class, "static_unknown", "{header}");
        assert!(reading.names_selection, "{header}");
    }
    Ok(())
}

#[test]
fn a_file_jest_may_run_keeps_the_reading() -> Result<(), String> {
    let plain = jest_manifest("");
    let ignoring = "module.exports = { testPathIgnorePatterns: ['/test/'] };\n";
    let named = plain.replace("\"jest\":\"^30\"", "\"jest\":\"^30\",\"mocha\":\"^11\"");
    let other_script = plain.replace("\"test\":\"jest\"", "\"test\":\"node run.js\"");
    let other_config = plain.replace(
        "\"test\":\"jest\"",
        "\"test\":\"jest\",\"e2e\":\"jest --config e2e.json\"",
    );
    let other_ignored = plain.replace(
        "\"test\":\"jest\"",
        "\"test\":\"jest\",\"e2e\":\"jest --testPathIgnorePatterns /unit/\"",
    );
    for (label, files) in [
        (
            "the defaults run it",
            vec![("package.json", plain.as_str())],
        ),
        (
            "another folder is ignored",
            vec![
                ("package.json", plain.as_str()),
                (
                    "jest.config.js",
                    "module.exports = { testPathIgnorePatterns: ['/unit/'] };\n",
                ),
            ],
        ),
        (
            "an expression that is not a literal path",
            vec![
                ("package.json", plain.as_str()),
                (
                    "jest.config.js",
                    "module.exports = { testPathIgnorePatterns: ['/(test|e2e)/'] };\n",
                ),
            ],
        ),
        (
            "projects",
            vec![
                ("package.json", plain.as_str()),
                (
                    "jest.config.js",
                    "module.exports = { projects: ['<rootDir>'], testPathIgnorePatterns: ['/test/'] };\n",
                ),
            ],
        ),
        (
            "a second Jest config",
            vec![
                ("package.json", plain.as_str()),
                ("jest.config.js", ignoring),
                ("jest.e2e.config.js", "module.exports = {};\n"),
            ],
        ),
        (
            "another script picks a config",
            vec![
                ("package.json", other_config.as_str()),
                ("jest.config.js", ignoring),
            ],
        ),
        (
            "another script replaces the ignored paths",
            vec![
                ("package.json", other_ignored.as_str()),
                ("jest.config.js", ignoring),
            ],
        ),
        (
            "no script runs jest",
            vec![
                ("package.json", other_script.as_str()),
                ("jest.config.js", ignoring),
            ],
        ),
        (
            "another runner is installed",
            vec![
                ("package.json", named.as_str()),
                ("jest.config.js", ignoring),
            ],
        ),
        (
            "another file loads it",
            vec![
                ("package.json", plain.as_str()),
                ("jest.config.js", ignoring),
                ("unit/all.test.ts", "import \"../test/m.test\";\n"),
            ],
        ),
    ] {
        let reading = read(&files, "test/m.test.ts", "")?;
        assert_eq!(reading.class, "exposed", "{label}");
        assert!(!reading.names_selection, "{label}");
    }
    Ok(())
}
