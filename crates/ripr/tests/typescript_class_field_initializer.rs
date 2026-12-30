//! RIPR-SPEC-0243 / #20705: a changed class field value has no owner, so the run
//! is incomplete and names the field instead of reading complete with nothing to
//! check. RIPR-SPEC-0027 / #21925 covers a comparison against an unchanged
//! field in an ordinary method. Every row uses the built binary.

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

/// The JSON report for a one-line edit (`from` to `to`) of the owner file
/// `src/history.ts`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    report_at("src/history.ts", files, source, from, to)
}

fn report_at(
    owner_path: &str,
    files: &[(&str, &str)],
    source: &str,
    from: &str,
    to: &str,
) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-class-field-{}-{}",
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
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(root, owner_path, &source.replacen(old_line, &new_line, 1))?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{owner_path} b/{owner_path}\n--- a/{owner_path}\n+++ b/{owner_path}\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
            line = at + 1
        ),
    )?;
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
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

const HISTORY: &str = "export class History {
  readonly limit = 1 > 2 ? 10 : 20 // entries
  static readonly step: number = 5
  options = {
    depth: 3,
  }
  label!: string

  size() {
    return 1
  }
}
";

const TEST: &str = "import { expect, test } from 'vitest'
import { History } from '../src/history'

test('defaults', () => {
  const history = new History()
  expect(history.limit).toBe(20)
  expect(history.size()).toBe(1)
})
";

fn edited(from: &str, to: &str) -> Result<Value, String> {
    report(&[("test/history.test.ts", TEST)], HISTORY, from, to)
}

#[test]
fn a_changed_field_value_makes_the_run_incomplete() -> Result<(), String> {
    for (from, to, line) in [
        ("1 > 2", "1 >= 2", 2),
        ("= 5", "= 6", 3),
        ("depth: 3", "depth: 4", 5),
        // The type changes, and so does the value.
        ("step: number = 5", "step: bigint = 5n", 3),
        ("static readonly step", "readonly step", 3),
    ] {
        let report = edited(from, to)?;
        let outcome = &report["analysis_outcome"];
        assert_eq!(outcome["analysis_complete"], false, "{from}: {outcome}");
        let limitations = outcome["outcome"]["limitations"].to_string();
        assert!(
            limitations.contains(&format!("class field initializer at src/history.ts:{line}")),
            "{from}: {outcome}"
        );
        // Running ripr again reads the same field the same way.
        assert_eq!(
            outcome["outcome"]["limitations"][0]["recovery"]["kind"], "verify_separately",
            "{from}: {outcome}"
        );
        assert_eq!(report["findings"], serde_json::json!([]), "{report}");
    }
    Ok(())
}

#[test]
fn an_edit_that_changes_no_field_value_keeps_the_run_complete() -> Result<(), String> {
    for (from, to) in [
        ("// entries", "// items"),
        ("label!: string", "label!: number"),
        ("step: number = 5", "step: number | string = 5"),
        ("static readonly step", "static step"),
        ("options = {", "options: { depth: number } = {"),
        (
            "readonly limit = 1 > 2 ? 10 : 20",
            "limit = (1 > 2 ? 10 : 20) as number",
        ),
    ] {
        let report = edited(from, to)?;
        assert_eq!(
            report["analysis_outcome"]["analysis_complete"], true,
            "{from}: {report}"
        );
    }
    Ok(())
}

#[test]
fn a_method_beside_a_field_keeps_its_finding_on_a_complete_run() -> Result<(), String> {
    let report = edited("return 1", "return 2")?;
    assert_eq!(
        report["findings"][0]["classification"], "exposed",
        "{report}"
    );
    assert_eq!(
        report["analysis_outcome"]["analysis_complete"], true,
        "{report}"
    );
    Ok(())
}

// RIPR-SPEC-0027 / #21925. Here the comparison changes, not the field.
const APP: &str = "export class App {
  max = 10;
  handle(n: number): number {
    if (n > this.max) {
      return 413;
    }
    return 200;
  }
}
";
const IMPORTS: &str = "import { beforeEach, expect, it, vi } from 'vitest';
import { App } from '../src/history.ts';
";
const AT: &str = "it('at', () => {
  expect(new App().handle(10)).toBe(413);
});
";
const BELOW: &str = "it('below', () => {
  expect(new App().handle(9)).toBe(200);
});
";

fn predicate(source: &str, test: &str) -> Result<Value, String> {
    comparison(source, test, "n > ", "n >= ", &[])
}

fn comparison(
    source: &str,
    test: &str,
    from: &str,
    to: &str,
    extra: &[(&str, &str)],
) -> Result<Value, String> {
    let mut files = vec![("test/history.test.ts", test)];
    files.extend_from_slice(extra);
    let report = report(&files, source, from, to)?;
    assert_eq!(report["schema_version"], "0.2");
    assert_eq!(
        report["analysis_outcome"]["analysis_complete"], true,
        "{report}"
    );
    let [finding] = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err(format!(
            "expected one finding for {source} / {test}: {report}"
        ));
    };
    assert_eq!(finding["probe"]["family"], "predicate", "{finding}");
    assert_eq!(
        finding["typescript_preview_card"]["owner"], "handle",
        "{finding}"
    );
    assert_eq!(finding["language_status"], "preview");
    for section in ["typescript_preview_card", "preview_actionability"] {
        assert_eq!(
            finding[section]["repair_packet_ready"], false,
            "{source} / {test}: {finding}"
        );
    }
    Ok(finding.clone())
}

#[test]
fn a_fresh_instance_at_its_literal_field_distinguishes_the_two_returns() -> Result<(), String> {
    for field in ["max = 10", "readonly max: number = 10", "private max = 10"] {
        let source = APP.replace("max = 10", field);
        for tests in [
            format!("{AT}{BELOW}"),
            format!("{BELOW}{AT}"),
            AT.replace("413", "200"),
        ] {
            let finding = predicate(&source, &format!("{IMPORTS}{tests}"))?;
            assert_eq!(
                finding["classification"], "exposed",
                "{field} / {tests}: {finding}"
            );
            assert_eq!(
                finding["preview_actionability"]["gap_state"],
                "already_observed"
            );
            assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
            assert_eq!(
                finding["typescript_preview_card"]["related_test"]["name"], "at",
                "{finding}"
            );
            let evidence = finding["evidence"].as_array().ok_or("missing evidence")?;
            assert!(
                evidence
                    .iter()
                    .any(|line| line == "typescript_oracle_observed: new App().handle(10)"),
                "{finding}"
            );
        }
    }
    let again = AT.replace("'at'", "'repeated'");
    let repeated = predicate(APP, &format!("{IMPORTS}{AT}{again}"))?;
    let metadata = repeated["evidence"]
        .as_array()
        .ok_or("missing oracle metadata")?;
    for fact in [
        "related_test_observer: test/history.test.ts:3",
        "typescript_oracle_evidence_ref: test/history.test.ts:4",
    ] {
        assert!(metadata.iter().any(|line| line == fact), "{repeated}");
    }
    assert_eq!(
        repeated["typescript_preview_card"]["related_test"]["name"],
        "at"
    );
    let renamed = APP
        .replace("max", "limit")
        .replace("10", "2_048")
        .replace("413", "400");
    let test = format!("{IMPORTS}{AT}")
        .replace("10", "2048")
        .replace("413", "400");
    let finding = predicate(&renamed, &test)?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    let below = predicate(APP, &format!("{IMPORTS}{BELOW}"))?;
    assert_eq!(below["classification"], "weakly_exposed", "{below}");
    assert_eq!(
        below["related_tests"][0]["miss"], "missing_input",
        "{below}"
    );
    assert!(
        below["missing"][0]
            .as_str()
            .is_some_and(|message| message.contains("10")),
        "{below}"
    );
    Ok(())
}

#[test]
fn the_expected_result_must_distinguish_the_edit_at_equality() -> Result<(), String> {
    for (old, new, class) in [
        ("n >= ", "n > ", "exposed"),
        ("n < ", "n <= ", "exposed"),
        ("n <= ", "n < ", "exposed"),
        ("n === ", "n >= ", "weakly_exposed"),
    ] {
        let source = APP.replace("n > ", old);
        let finding = comparison(&source, &format!("{IMPORTS}{AT}"), old, new, &[])?;
        assert_eq!(finding["classification"], class, "{source}: {finding}");
    }
    let wrong = AT.replace("413", "777");
    let above = AT.replace("'at'", "'above'").replace("10", "11");
    let middle = predicate(APP, &format!("{IMPORTS}{BELOW}{wrong}{above}"))?;
    assert_eq!(middle["classification"], "weakly_exposed", "{middle}");
    assert_eq!(
        middle["typescript_preview_card"]["related_test"]["name"], "at",
        "{middle}"
    );
    let evidence = middle["evidence"].as_array().ok_or("missing evidence")?;
    for fact in [
        "typescript_oracle_observed: new App().handle(10)",
        "typescript_oracle_expected: 777",
    ] {
        assert!(evidence.iter().any(|line| line == fact), "{middle}");
    }
    // A second test that fails on both versions takes nothing from the first,
    // which passes on one version alone.
    let off_boundary = BELOW.replace("200", "413");
    let conflicting = AT.replace("'at'", "'also at'").replace("413", "200");
    for sibling in [off_boundary, conflicting] {
        let finding = predicate(APP, &format!("{IMPORTS}{AT}{sibling}"))?;
        assert_eq!(finding["classification"], "exposed", "{finding}");
    }
    for (source, tests, reason) in [
        (
            APP.replace("return 200", "return 413"),
            AT.to_string(),
            "Both branches",
        ),
        (APP.to_string(), AT.replace("413", "777"), "neither"),
    ] {
        let finding = predicate(&source, &format!("{IMPORTS}{tests}"))?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
        assert!(
            finding["missing"][0]
                .as_str()
                .is_some_and(|text| text.contains(reason)),
            "{finding}"
        );
        assert!(
            !finding.to_string().contains("boundary_input_not_matched"),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn static_fields_stay_unknown_and_a_local_name_for_this_is_read() -> Result<(), String> {
    for declaration in [
        "const that: App = this;",
        "let that = this;",
        "const that = this; // instance",
    ] {
        let source = APP
            .replace("if (", &format!("{declaration}\n    if ("))
            .replace("this.max", "that.max");
        let at = predicate(&source, &format!("{IMPORTS}{AT}"))?;
        assert_eq!(at["classification"], "exposed", "{at}");
        let finding = predicate(&source, &format!("{IMPORTS}{BELOW}"))?;
        assert!(
            finding["missing"][0]
                .as_str()
                .is_some_and(|text| text.contains("that.max") && text.contains("cannot")),
            "{finding}"
        );
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
    }
    for (source, operand, receiver) in [
        (APP.to_owned(), "this . max", "new App()"),
        (
            APP.replace("max = 10", "static max = 10")
                .replace("  handle(", "  static handle("),
            "App.max",
            "App",
        ),
        (
            APP.replace("max = 10", "static max = 10")
                .replace("  handle(", "  static handle("),
            "this.max",
            "App",
        ),
        (
            APP.replace("if (", "const that = this;\n    if ("),
            "that.max",
            "new App()",
        ),
    ] {
        let source = source.replace("this.max", operand);
        for case in [AT, BELOW] {
            let test = format!("{IMPORTS}{case}").replace("new App()", receiver);
            let finding = predicate(&source, &test)?;
            if case == AT && receiver == "new App()" {
                assert_eq!(finding["classification"], "exposed", "{source}: {finding}");
                continue;
            }
            assert_eq!(
                finding["classification"], "weakly_exposed",
                "{source}: {finding}"
            );
            assert!(
                finding["missing"][0]
                    .as_str()
                    .is_some_and(|text| text.contains(operand) && text.contains("cannot")),
                "{finding}"
            );
            assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
            assert!(
                !finding.to_string().contains("boundary_input_not_matched"),
                "{finding}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_runner_override_or_filtered_test_cannot_verify_the_field() -> Result<(), String> {
    let config = (
        "vitest.config.ts",
        "export default { test: { setupFiles: ['./setup.ts'] } };",
    );
    let setup = (
        "setup.ts",
        "import { App } from './src/history.ts'; App.prototype.handle = () => 413;",
    );
    let exclude_config = (
        "ripr.toml",
        "[languages]\nenabled = ['typescript']\n[languages.typescript]\nexcluded_file_patterns = ['*.config.ts']\n",
    );
    let filtered = (
        "package.json",
        r#"{"type":"module","scripts":{"test":"vitest run test/other.test.ts"},"devDependencies":{"vitest":"*"}}"#,
    );
    let other = (
        "test/other.test.ts",
        "import { expect, it } from 'vitest'; it('other', () => { expect(1).toBe(1); });",
    );
    // A visible setup write replaces the method before the test runs.
    // Without that evidence the call stays related, but cannot prove the field.
    for (extra, expected) in [
        (vec![config, setup], "no_static_path"),
        (vec![exclude_config, config, setup], "weakly_exposed"),
        (vec![filtered, other], "weakly_exposed"),
    ] {
        let finding = comparison(APP, &format!("{IMPORTS}{AT}"), "n > ", "n >= ", &extra)?;
        assert_eq!(finding["classification"], expected, "{finding}");
        if expected == "no_static_path" {
            assert_eq!(finding["related_tests"], serde_json::json!([]));
        }
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
        assert_eq!(finding["preview_actionability"]["gap_state"], "unknown");
    }
    Ok(())
}

#[test]
fn a_nested_package_can_replace_the_method_before_the_test_runs() -> Result<(), String> {
    let test = format!("{IMPORTS}{AT}");
    let files = [
        ("packages/demo/test/history.test.ts", test.as_str()),
        (
            "packages/demo/package.json",
            r#"{"type":"module","scripts":{"test":"vitest run --config ./custom.ts"},"devDependencies":{"vitest":"*"}}"#,
        ),
        (
            "packages/demo/custom.ts",
            "export default {test:{setupFiles:['./setup.ts']}};",
        ),
        (
            "packages/demo/setup.ts",
            "import { App } from './src/history.ts'; App.prototype.handle = () => 413;",
        ),
    ];
    let report = report_at("packages/demo/src/history.ts", &files, APP, "n > ", "n >= ")?;
    assert_eq!(
        report["analysis_outcome"]["analysis_complete"], true,
        "{report}"
    );
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "weakly_exposed", "{report}");
    assert_eq!(
        finding["preview_actionability"]["gap_state"], "unknown",
        "{finding}"
    );
    assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
    assert_eq!(
        finding["typescript_preview_card"]["repair_packet_ready"],
        false
    );
    Ok(())
}

#[test]
fn a_comment_on_the_guard_does_not_establish_a_missed_boundary() -> Result<(), String> {
    let source = APP.replace("max = 10;", "max = 10;\n  constructor() { this.max = 9; }");
    let at_nine = format!("{IMPORTS}{AT}").replace("handle(10)", "handle(9)");
    let tests = at_nine.replace("handle(9)", "handle(10)");
    for guard in [
        "if (n > this.max) { // compare",
        "if (n > this.max) { /* compare */",
    ] {
        let source = source.replace("if (n > this.max) {", guard);
        // The constructor makes the limit 9, so only a call with 9 notices.
        let noticed = predicate(&source, &at_nine)?;
        assert_eq!(noticed["classification"], "exposed", "{noticed}");
        let finding = predicate(&source, &tests)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
        assert!(
            finding["missing"][0]
                .as_str()
                .is_some_and(|s| s.contains("this.max") && s.contains("cannot")),
            "{finding}"
        );
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
        assert!(
            !finding.to_string().contains("boundary_input_not_matched"),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn uncertain_field_values_do_not_imply_a_missing_boundary_call() -> Result<(), String> {
    for (field, operand, receiver) in [
        ("max = 8 + 1;", "this.max", "new App()"),
        (
            "max = 10;\n  constructor() { this.max = 9; }",
            "this.max",
            "new App()",
        ),
        (
            "constructor(public max: number) {}",
            "this.max",
            "new App(8)",
        ),
        (
            "max = 10;\n  reset = (this.max = 9);",
            "this.max",
            "new App()",
        ),
        ("get max() { return 9; }", "this.max", "new App()"),
        ("static max = 10;", "App.max", "new App()"),
        ("#max = 9;", "this.#max", "new App()"),
    ] {
        let source = APP.replace("max = 10;", field).replace("this.max", operand);
        let test = format!("{IMPORTS}{AT}").replace("new App()", receiver);
        let finding = predicate(&source, &test)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{field}: {finding}"
        );
        assert_eq!(finding["preview_actionability"]["gap_state"], "unknown");
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
        let missing = finding["missing"][0].as_str().ok_or("missing reason")?;
        assert!(
            missing.contains(operand) && missing.contains("cannot"),
            "{field}: {finding}"
        );
        assert!(
            !finding.to_string().contains("no strong assertion observes"),
            "{finding}"
        );
        assert!(
            !finding.to_string().contains("boundary_input_not_matched"),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn a_write_override_or_unchecked_call_cannot_borrow_a_field_value() -> Result<(), String> {
    for source in [
        APP.replace("if (", "this.max = 9;\n    if ("),
        APP.replace("if (", "this['max']--;\n    if ("),
        APP.replace("if (", "n++;\n    if ("),
        APP.replace("if (", "if (n === 10) return 413;\n    if ("),
        APP.replace("n: number", "n: number, k = (this.max = 9)"),
        APP.replace("max = 10;", "max = 10;\n  ['max'] = 9;"),
        format!(
            "class Base {{ get max() {{ return 9; }} }}\n{}",
            APP.replace("App {", "App extends Base {")
                .replace("max = 10;", "")
        ),
    ] {
        let finding = predicate(&source, &format!("{IMPORTS}{AT}"))?;
        assert_ne!(finding["classification"], "exposed", "{source}: {finding}");
        assert_eq!(
            finding["missing_discriminators"],
            serde_json::json!([]),
            "{source}: {finding}"
        );
    }
    for body in [
        "const x = new App(); x.max = 9; expect(x.handle(10)).toBe(413);",
        "const C = App; expect(new C().handle(10)).toBe(413);",
        "const x = new App(); const alias = x; alias.max = 9; expect(x.handle(10)).toBe(413);",
        "const x = new App(); const y = new App(); y.max = 9; x.handle(10); expect(y.handle(10)).toBe(413);",
        "class Other extends App { max = 9; } expect(new Other().handle(10)).toBe(413);",
        "new App().handle(10); expect(new App().handle(9)).toBe(200);",
        "const other = { handle() { return 413; } }; new App().handle(9); expect(other.handle(10)).toBe(413);",
        "expect(new App().handle(10) > 0).toBe(true);",
        "if (false) expect(new App().handle(10)).toBe(413);",
        "expect(new App().handle(10)).not.toBe(777);",
    ] {
        let test = format!("{IMPORTS}it('case', () => {{\n  {body}\n}});\n");
        let finding = predicate(APP, &test)?;
        assert_ne!(finding["classification"], "exposed", "{body}: {finding}");
    }
    Ok(())
}

/// Running the test through both versions reads what the constructor, a
/// private field and a local instance give.
#[test]
fn a_field_the_test_run_shows_gets_credit() -> Result<(), String> {
    for (field, operand, receiver) in [
        (
            "constructor(public max: number) {}",
            "this.max",
            "new App(10)",
        ),
        ("#max = 10;", "this.#max", "new App()"),
    ] {
        let source = APP.replace("max = 10;", field).replace("this.max", operand);
        let test = format!("{IMPORTS}{AT}").replace("new App()", receiver);
        let finding = predicate(&source, &test)?;
        assert_eq!(finding["classification"], "exposed", "{field}: {finding}");
    }
    let local = "it('case', () => {\n  const x = new App(); expect(x.handle(10)).toBe(413);\n});\n";
    let finding = predicate(APP, &format!("{IMPORTS}{local}"))?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn unchanged_literal_and_module_constant_comparisons_still_get_credit() -> Result<(), String> {
    for source in [
        APP.replace("this.max", "10"),
        format!("const MAX = 10;\n{}", APP.replace("this.max", "MAX")),
    ] {
        let finding = predicate(&source, &format!("{IMPORTS}{AT}"))?;
        assert_eq!(finding["classification"], "exposed", "{source}: {finding}");
    }
    Ok(())
}
