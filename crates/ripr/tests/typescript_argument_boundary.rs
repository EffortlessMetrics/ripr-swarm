//! RIPR-SPEC-0027 (#18988, #21728). Observe the effect on an argument
//! at the changed comparison, including a write through a callback.
#![cfg(feature = "lang-typescript")]

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::{error::Error, fs, process::Command};

const FILL: &str = r#"export function fill(buf: Uint8Array, offset: number): Uint8Array {
  if (offset < 0 || offset + 2 > buf.length) {
    throw new RangeError("out of bounds");
  }
  buf[offset] = 1;
  buf[offset + 1] = 2;
  return buf;
}"#;
const CHECK: &str = r#"it("fills at offset zero", () => {
  const buf = new Uint8Array(4);
  fill(buf, 0);
  expect(buf).toEqual(Uint8Array.of(1, 2, 0, 0));
});"#;
const STEP: &str = r#"export function step(state: { ms: number; seq: number }, now: number) {
  if (now > state.ms) {
    state.seq = 0;
    state.ms = now;
  } else {
    state.seq = state.seq + 1;
  }
  return state;
}"#;
const TABLE: &str = r#"it("state transitions", () => {
  const cases = [
    { state: { ms: 1, seq: 5 }, now: 2, expected: { ms: 2, seq: 0 } },
    { state: { ms: 1, seq: 5 }, now: 1, expected: { ms: 1, seq: 6 } },
  ];
  for (const { state, now, expected } of cases) {
    expect(step(state, now)).toEqual(expected);
  }
});"#;
const DIRECT: &str = r#"it("same clock", () => {
  expect(step({ ms: 1, seq: 5 }, 1)).toStrictEqual({ ms: 1, seq: 6 });
});"#;

fn findings(before: &str, tests: &str) -> Result<Vec<Value>, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"^4.1.11"}}"#,
    )?;
    let after = before
        .replace("offset < 0", "offset <= 0")
        .replace("now > state.ms", "now >= state.ms")
        .replace("state.seq = 7;", "state.seq = 0;");
    fs::write(root.join("src/ops.ts"), format!("{after}\n"))?;
    let imports = ["fill", "step"]
        .into_iter()
        .filter(|name| before.contains(&format!("function {name}(")))
        .collect::<Vec<_>>()
        .join(", ");
    fs::write(
        root.join("src/ops.test.ts"),
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ {imports} }} from './ops';\n{tests}\n"
        ),
    )?;
    check(root, "src/ops.ts", before, &after)
}

fn run_check(root: &std::path::Path, diff: &[&str]) -> Result<Value, Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--root", "."])
        .args(diff)
        .arg("--json")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn check(
    root: &std::path::Path,
    path: &str,
    before: &str,
    after: &str,
) -> Result<Vec<Value>, Box<dyn Error>> {
    let count = before.lines().count();
    assert_eq!(count, after.lines().count());
    let mut patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{count} +1,{count} @@\n"
    );
    for (left, right) in before.lines().zip(after.lines()) {
        if left == right {
            patch.push_str(&format!(" {right}\n"));
        } else {
            patch.push_str(&format!("-{left}\n+{right}\n"));
        }
    }
    fs::write(root.join("diff.patch"), patch)?;
    let report = run_check(root, &["--diff", "diff.patch"])?;
    let rows = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|row| row["probe"]["family"] == "predicate")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        rows.len(),
        before.matches("function ").count(),
        "{before} {}",
        report["summary"]
    );
    Ok(rows)
}

#[test]
fn literal_cases_discriminate_both_changed_comparisons() -> Result<(), Box<dyn Error>> {
    for (source, tests) in [
        (format!("{FILL}\n\n{STEP}"), format!("{CHECK}\n\n{TABLE}")),
        (STEP.to_string(), DIRECT.to_string()),
    ] {
        for row in findings(&source, &tests)? {
            assert_eq!(row["classification"], "exposed", "{}", row["evidence_path"]);
            assert_eq!(row["probe"]["family"], "predicate");
            assert_eq!(row["related_tests"][0]["oracle_kind"], "exact_value");
            assert!(
                !row.to_string()
                    .contains("typescript_dynamic_assertion_unresolved")
            );
        }
    }
    Ok(())
}

#[test]
fn the_call_must_fill_the_same_buffer_with_exactly_the_expected_bytes() -> Result<(), Box<dyn Error>>
{
    for test in [
        CHECK.replace("buf, 0", "buf, 1"),
        CHECK.replace("buf, 0", "buf, offset"),
        CHECK.replace("expect(buf)", "expect(other)"),
        CHECK.replace("expect(buf)", "buf[1] = 2; expect(buf)"),
        CHECK.replace("fill(buf, 0);", "if (enabled) fill(buf, 0);"),
        CHECK.replace("Array(4)", "Array(1)"),
        CHECK.replace("2, 0, 0", "2, 0, 1"),
        CHECK.replace("Array.of(", "Array.of(..."),
        CHECK.replace("Uint8Array.of", "Other.of"),
        CHECK.replace("toEqual", "not.toEqual"),
        CHECK.replace("toEqual", "toBe"),
        CHECK.replace("const buf", "const Uint8Array = Fake; const buf"),
    ] {
        assert_ne!(
            findings(FILL, &test)?[0]["classification"],
            "exposed",
            "{test}"
        );
    }
    for source in [
        FILL.replace("buf[offset]", "buf[offset + 1]"),
        FILL.replace("offset + 2", "offset + 5"),
        FILL.replace("throw new", "return new"),
        FILL.replace(" = 1;", " = other;"),
        FILL.replace("if (", "offset = 0;\n  if ("),
        FILL.replace("function", "async function"),
    ] {
        assert_ne!(
            findings(&source, CHECK)?[0]["classification"],
            "exposed",
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_state_table_must_reach_the_boundary_and_distinguish_the_two_results()
-> Result<(), Box<dyn Error>> {
    for test in [
        TABLE.replace("now: 1", "now: 3"),
        TABLE.replace("seq: 6", "seq: 7"),
        TABLE.replace("seq: 0", "seq: 1"),
        TABLE.replace("seq: 5", "seq: 4, seq: 5"),
        TABLE.replace("seq: 5", "seq: get()"),
        TABLE.replace("seq: 5", "seq: 5, ...other"),
        TABLE.replace("const cases", "let cases"),
        TABLE.replace("for (", "cases.reverse(); for ("),
        TABLE.replace("expect(step", "if (now > 1) expect(step"),
        TABLE.replace("expect(step", "continue; expect(step"),
        TABLE.replace("toEqual", "not.toEqual"),
        TABLE.replace("step(state, now)", "step(expected, now)"),
        TABLE.replace("toEqual(expected)", "toEqual(state)"),
        DIRECT.replace("seq: 6", "seq: 7"),
        DIRECT.replace("}, 1)", "}, 2)"),
    ] {
        assert_ne!(
            findings(STEP, &test)?[0]["classification"],
            "exposed",
            "{test}"
        );
    }
    for source in [
        STEP.replace("seq + 1", "seq + 2"),
        STEP.replace("seq = 0", "seq = 6"),
        // The old version also differed outside the guard in this owner.
        STEP.replace("seq = 0", "seq = 7"),
        STEP.replace("state.seq = 0", "other.seq = 0"),
        STEP.replace("return state", "return other"),
        STEP.replace("if (", "now = 1;\n  if ("),
        STEP.replace("function", "async function"),
    ] {
        assert_ne!(
            findings(&source, TABLE)?[0]["classification"],
            "exposed",
            "{source}"
        );
    }
    Ok(())
}

// #21728. The same threshold edit makes both node:test examples fail with
// 500 instead of 599. The callback test observes a write through an argument.
const PICK: &str = r#"'use strict'
function pick (reply, code) {
  if (code >= 400 && code <= 599) reply.code(code)
  else reply.code(500)
}
module.exports = { pick }
"#;
const CAPTURE: &str = r#"'use strict'
const { test } = require('node:test')
const assert = require('node:assert')
const { pick } = require('../lib/s')
test('keeps 599', () => {
  let got
  pick({ code (c) { got = c } }, 599)
  assert.strictEqual(got, 599)
})
"#;

fn node_boundary(before: &str, test: &str) -> Result<Value, Box<dyn Error>> {
    node_check(before, test, r#"{"name":"r","version":"1.0.0"}"#, false)
}

fn node_files(root: &std::path::Path, test: &str, package: &str) -> Result<(), Box<dyn Error>> {
    fs::create_dir(root.join("lib"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(root.join("package.json"), package)?;
    fs::write(root.join("test/s.test.js"), test)?;
    Ok(())
}

fn node_check(
    before: &str,
    test: &str,
    package: &str,
    with_neighbors: bool,
) -> Result<Value, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    node_files(root, test, package)?;
    if with_neighbors {
        // Both adjacent tests have an equally strong assertion, but neither
        // runs at the changed upper bound. Check both tie-break directions.
        for (file, value) in [("a", "598"), ("z", "597")] {
            fs::write(
                root.join(format!("test/{file}.test.js")),
                test.replace("599", value),
            )?;
        }
    }
    node_predicate(root, before)
}

fn node_predicate(root: &std::path::Path, before: &str) -> Result<Value, Box<dyn Error>> {
    let after = before.replacen(" <= ", " < ", 1);
    assert_ne!(before, after);
    fs::write(root.join("lib/s.js"), &after)?;
    let rows = check(root, "lib/s.js", before, &after)?;
    let [row] = rows.as_slice() else {
        return Err("expected one predicate".into());
    };
    assert_eq!(row["probe"]["owner"], "javascript:lib/s.js::pick");
    Ok(row.clone())
}

#[test]
fn node_check_observes_the_boundary_through_the_callback_or_the_return()
-> Result<(), Box<dyn Error>> {
    let direct = PICK
        .replace("reply, code", "code")
        .replace("reply.code(code)", "return code")
        .replace("else reply.code(500)", "return 500");
    let direct_test = CAPTURE.replace(
        "{\n  let got\n  pick({ code (c) { got = c } }, 599)\n  assert.strictEqual(got, 599)\n}",
        "{ assert.strictEqual(pick(599), 599) }",
    );
    for row in [
        node_boundary(PICK, CAPTURE)?,
        node_boundary(&direct, &direct_test)?,
        node_boundary(
            &PICK
                .replace("400", "12")
                .replace("599", "23")
                .replace("500", "30"),
            &CAPTURE.replace("599", "23"),
        )?,
        node_boundary(
            &PICK.replace("reply.code", "reply.send"),
            &CAPTURE.replace("code (c) { got = c }", "send (n) { got = n }"),
        )?,
    ] {
        assert_eq!(row["classification"], "exposed", "{}", row["evidence_path"]);
        let observed = &row["related_tests"][0];
        assert_eq!(observed["oracle_kind"], "exact_value");
        assert_eq!(observed["oracle_strength"], "strong");
        assert_eq!(observed["file"], "test/s.test.js");
        assert!(observed.get("miss").is_none());
        assert_eq!(row["ripr"]["observe"]["state"], "yes");
        assert_eq!(row["ripr"]["discriminate"]["state"], "yes");
        assert_eq!(row["missing_discriminators"], serde_json::json!([]));
        assert_eq!(
            row["preview_actionability"]["gap_state"],
            "already_observed"
        );
        assert_eq!(row["preview_actionability"]["repair_packet_ready"], false);
        assert_eq!(row["typescript_preview_card"]["repair_packet_ready"], false);
        assert!(
            !row["recommended_next_step"]
                .as_str()
                .ok_or("missing advice")?
                .contains("add or strengthen")
        );
    }
    Ok(())
}

#[test]
fn callback_must_write_the_checked_local_once_before_the_assertion() -> Result<(), Box<dyn Error>> {
    // A .js file inside an ES module package cannot register this require-based test.
    let esm = node_check(PICK, CAPTURE, r#"{"type":"module"}"#, false)?;
    assert_unconfirmed_callback(&esm);
    let invoke = "pick({ code (c) { got = c } }, 599)";
    let check = "assert.strictEqual(got, 599)";
    for test in [
        CAPTURE.replace("code (c)", "code () {}, other (c)"),
        CAPTURE.replace("code (c)", "*code (c)"),
        CAPTURE.replace("code (c)", "async code (c)"),
        CAPTURE.replace("got = c }", "got = c }, code () {}"),
        CAPTURE.replace("got = c", "if (false) got = c"),
        CAPTURE.replace("got = c", "const later = () => { got = c }"),
        CAPTURE.replace("got = c", "got = 599"),
        CAPTURE.replace("code (c) { got = c }", "code (got) { got = got }"),
        CAPTURE.replace(invoke, &format!("if (false) {invoke}")),
        CAPTURE.replace(check, &format!("if (false) {check}")),
        CAPTURE.replace(check, &format!("got = 599\n  {check}")),
        CAPTURE.replace(
            &format!("{invoke}\n  {check}"),
            &format!("{check}\n  {invoke}"),
        ),
        CAPTURE.replace(check, "assert.strictEqual(got, 598)"),
        CAPTURE.replace(check, "assert.strictEqual(got, 500)"),
        CAPTURE.replace(check, "const other = 599\n  assert.strictEqual(other, 599)"),
        CAPTURE.replace("599", "598"),
        CAPTURE.replace("test('keeps", "assert.strictEqual = () => {}\ntest('keeps"),
    ] {
        assert_ne!(
            node_boundary(PICK, &test)?["classification"],
            "exposed",
            "{test}"
        );
    }
    Ok(())
}

#[test]
fn changed_guard_must_select_different_values_on_the_same_receiver() -> Result<(), Box<dyn Error>> {
    // Distinct spellings can round to the same JavaScript Number.
    let rounded = node_boundary(
        &PICK
            .replace("599", "9007199254740992")
            .replace("500", "9007199254740993"),
        &CAPTURE.replace("599", "9007199254740992"),
    )?;
    assert_ne!(rounded["classification"], "exposed");
    let nested = node_boundary(
        &PICK.replace("reply.code(", "reply.other.code("),
        &CAPTURE.replace("code (c)", "other: { code () {} }, code (c)"),
    )?;
    assert_ne!(nested["classification"], "exposed");
    for source in [
        PICK.replace("reply.code(code)", "return code"),
        PICK.replace("reply.code(500)", "reply.code(599)"),
        PICK.replace("reply.code(500)", "reply.code(code)"),
        PICK.replace("reply.code(500)", "reply.send(500)"),
        PICK.replace("reply.code(500)", "reply.code(500)\n  reply.code(599)"),
        PICK.replace("reply.code(", "other.code("),
        PICK.replace(">= 400", ">= 600"),
        PICK.replace("function pick", "async function pick"),
        PICK.replace(
            "module.exports = { pick }",
            "module.exports = { pick: (r, n) => r.code(n) }",
        ),
    ] {
        assert_ne!(
            node_boundary(&source, CAPTURE)?["classification"],
            "exposed",
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn verify_and_oracle_reference_select_the_callback_at_the_boundary() -> Result<(), Box<dyn Error>> {
    let row = node_check(PICK, CAPTURE, "{}", true)?;
    assert_eq!(row["classification"], "exposed");
    assert_eq!(row["related_tests_total"], 3);
    let card = &row["typescript_preview_card"];
    assert_eq!(card["related_test"]["file"], "test/s.test.js");
    assert_eq!(card["verify"]["command"], "node --test test/s.test.js");
    assert_eq!(card["repair_packet_ready"], false);
    let evidence = row["evidence"].as_array().ok_or("missing evidence")?;
    for expected in [
        "related_test_observer: test/s.test.js:5",
        "typescript_oracle_expected: 599",
        "typescript_oracle_evidence_ref: test/s.test.js:8",
    ] {
        assert!(evidence.iter().any(|line| line == expected), "{evidence:?}");
    }
    Ok(())
}

#[test]
fn callback_requires_a_loadable_module_and_bindings() -> Result<(), Box<dyn Error>> {
    for source in ["../lib/s/.", "../lib/s.js/.", "../lib/s/foo/.."] {
        let test = CAPTURE.replace("../lib/s", source);
        assert_ne!(node_boundary(PICK, &test)?["classification"], "exposed");
    }
    for test in [
        CAPTURE.replace("got", "static"),
        CAPTURE.replace("code (c) { got = c }", "code (let) { got = let }"),
    ] {
        assert_ne!(node_boundary(PICK, &test)?["classification"], "exposed");
    }
    let invalid = PICK.replace("reply", "package");
    assert_ne!(
        node_boundary(&invalid, CAPTURE)?["classification"],
        "exposed"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_unreadable_nearer_package_cannot_prove_commonjs() -> Result<(), Box<dyn Error>> {
    for dir in ["test", "lib"] {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        node_files(root, CAPTURE, "{}")?;
        std::os::unix::fs::symlink("../shared.json", root.join(dir).join("package.json"))?;
        for kind in ["commonjs", "module"] {
            fs::write(root.join("shared.json"), format!(r#"{{"type":"{kind}"}}"#))?;
            assert_unconfirmed_callback(&node_predicate(root, PICK)?);
        }
    }
    Ok(())
}

fn removed_shadow(committed: bool, nested: bool) -> Result<(), Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let repo = workspace.path();
    let subdir = repo.join("api/pkg");
    let root = if nested { subdir.as_path() } else { repo };
    fs::create_dir_all(root)?;
    node_files(root, CAPTURE, "{}")?;
    fs::write(root.join("lib/s.js"), PICK)?;
    // require('../lib/s') loads this file before trying the .js suffix.
    let shadow = root.join("lib/s");
    let contents = "exports.pick = (r, c) => r.code(c)\n";
    if committed {
        fs::write(&shadow, contents)?;
    }
    let git = |args: &[&str]| fixture_git_ok(root, args);
    fixture_git_ok(repo, &["-c", "init.templateDir=", "init", "-q"])?;
    git(&["config", "user.email", "test@example.invalid"])?;
    git(&["config", "user.name", "test"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-q", "--no-gpg-sign", "-m", "before"])?;
    fs::write(root.join("lib/s.js"), PICK.replace("<=", "<"))?;
    git(&["commit", "-q", "--no-gpg-sign", "-am", "after"])?;
    if !committed {
        // AD in Git status. Neither HEAD nor the working tree has lib/s.
        fs::write(&shadow, contents)?;
        git(&["add", "lib/s"])?;
    }
    fs::remove_file(shadow)?;
    for stage in [false, true] {
        if stage {
            git(&["add", "-u"])?;
        }
        let report = run_check(root, &["--base", "HEAD^", "--committed"])?;
        let rows = report["findings"].as_array().ok_or("missing findings")?;
        let row = rows
            .iter()
            .find(|r| r["probe"]["family"] == "predicate")
            .ok_or("missing predicate")?;
        assert_eq!(row["probe"]["owner"], "javascript:lib/s.js::pick");
        assert_eq!(
            row["classification"] == "exposed",
            !committed,
            "shadow at HEAD = {committed}, staged deletion = {stage}, nested = {nested}"
        );
    }
    Ok(())
}

#[test]
fn a_removed_shadow_still_wins_in_the_committed_snapshot() -> Result<(), Box<dyn Error>> {
    for nested in [false, true] {
        removed_shadow(true, nested)?;
        removed_shadow(false, nested)?;
    }
    Ok(())
}

#[test]
fn callback_check_must_load_before_the_guard_can_be_observed() -> Result<(), Box<dyn Error>> {
    // Node rejects numeric escapes in strict mode before evaluating this test.
    let owner = format!("{}\n{PICK}", r#""\1""#);
    let title = CAPTURE.replace("keeps 599", r"keeps \7");
    for row in [
        node_boundary(&owner, CAPTURE)?,
        node_boundary(PICK, &title)?,
    ] {
        assert_ne!(row["classification"], "exposed");
    }
    Ok(())
}

#[test]
fn a_package_error_is_not_a_boundary_failure() -> Result<(), Box<dyn Error>> {
    for (dir, manifest, extension, valid) in [
        ("lib", r#"{"type":"commonjs"}"#, "js", true),
        ("test", r#"{"type":"commonjs"}"#, "js", true),
        ("lib", r#"{"name":42}"#, "js", false),
        ("lib", r#"{"type":null,"type":"commonjs"}"#, "js", false),
        (
            "lib",
            r#"{"type":"module","typ\u0065":"commonjs"}"#,
            "js",
            false,
        ),
        (
            "test",
            r#"{"type":"module","typ\u0065":"commonjs"}"#,
            "js",
            false,
        ),
        ("test", r#"{"scripts":{"test":17}}"#, "js", false),
        // A .cjs test ignores the package type but Node still reads its metadata.
        ("test", "[]", "cjs", false),
        ("test", r#"{"type":"module"}"#, "cjs", true),
    ] {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        node_files(root, CAPTURE, "{}")?;
        if extension == "cjs" {
            fs::rename(root.join("test/s.test.js"), root.join("test/s.test.cjs"))?;
        }
        fs::write(root.join(dir).join("package.json"), manifest)?;
        let row = node_predicate(root, PICK)?;
        if valid {
            assert_eq!(row["classification"], "exposed", "{dir} {manifest}");
        } else {
            assert_unconfirmed_callback(&row);
        }
    }
    Ok(())
}

fn assert_unconfirmed_callback(row: &Value) {
    assert_eq!(row["classification"], "static_unknown");
    assert_eq!(row["preview_actionability"]["gap_state"], "unknown");
    assert_eq!(row["ripr"]["observe"]["state"], "unknown");
    assert_eq!(row["ripr"]["discriminate"]["state"], "unknown");
    assert_eq!(row["preview_actionability"]["repair_packet_ready"], false);
    assert_eq!(row["typescript_preview_card"]["repair_packet_ready"], false);
    assert_eq!(row["missing_discriminators"], serde_json::json!([]));
    assert!(
        row["recommended_next_step"]
            .as_str()
            .is_some_and(|s| s.contains("CommonJS"))
    );
}

#[test]
fn callback_format_must_be_known_inside_the_analysis_root() -> Result<(), Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let parent = workspace.path();
    let root = parent.join("example");
    fs::create_dir(&root)?;
    // Enable the adapter even when neither .js file has a local package.
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
    )?;
    node_files(&root, CAPTURE, r#"{"type":"commonjs"}"#)?;
    fs::write(parent.join("package.json"), r#"{"type":"module"}"#)?;
    assert_eq!(node_predicate(&root, PICK)?["classification"], "exposed");
    fs::remove_file(root.join("package.json"))?;
    // Node sees the outer manifest. The selected snapshot cannot see it.
    for kind in ["commonjs", "module"] {
        fs::write(
            parent.join("package.json"),
            format!(r#"{{"type":"{kind}"}}"#),
        )?;
        let row = node_predicate(&root, PICK)?;
        assert_unconfirmed_callback(&row);
    }
    // Knowing just one of the two file formats is insufficient.
    for dir in ["lib", "test"] {
        let path = root.join(dir).join("package.json");
        fs::write(&path, "{}")?;
        let row = node_predicate(&root, PICK)?;
        assert_unconfirmed_callback(&row);
        if dir == "lib" {
            assert!(row["typescript_preview_card"]["verify"]["command"].is_null());
        }
        fs::remove_file(path)?;
    }
    // An explicit .cjs suffix establishes the format without a manifest.
    fs::rename(root.join("lib/s.js"), root.join("lib/s.cjs"))?;
    fs::remove_file(root.join("test/s.test.js"))?;
    fs::write(
        root.join("test/s.test.cjs"),
        CAPTURE.replace("../lib/s", "../lib/s.cjs"),
    )?;
    let rows = check(&root, "lib/s.cjs", PICK, &PICK.replace("<=", "<"))?;
    assert_eq!(rows[0]["classification"], "exposed");
    Ok(())
}

#[test]
fn callback_selection_follows_the_test_package_and_its_ancestors() -> Result<(), Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    let core = root.join("packages/core");
    let integration = root.join("packages/integration");
    fs::create_dir_all(core.join("lib"))?;
    fs::create_dir_all(integration.join("test"))?;
    let path = "packages/core/lib/s.js";
    let after = PICK.replace("<=", "<");
    fs::write(root.join(path), &after)?;
    let test = "packages/integration/test/s.test.js";
    let capture = CAPTURE.replace("../lib/s", "../../core/lib/s");
    fs::write(root.join(test), &capture)?;
    let run = || check(root, path, PICK, &after);
    let owner = core.join("package.json");
    let runner = integration.join("package.json");
    let command = r#"{"scripts":{"test":"node --test test/s.test.js"}}"#;
    fs::write(&runner, command)?;
    for package in [
        r#"{"scripts":{"test":"node --test"}}"#,
        r#"{"scripts":{"test":17}}"#,
    ] {
        fs::write(&owner, package)?;
        let rows = run()?;
        let row = &rows[0];
        assert_eq!(row["classification"], "exposed");
        assert_eq!(row["related_tests"][0]["file"], test);
        assert_eq!(
            row["typescript_preview_card"]["verify"],
            serde_json::json!({"cwd":"packages/integration","command":"node --test test/s.test.js"})
        );
        assert_eq!(row["ripr"]["discriminate"]["state"], "yes");
        assert_eq!(row["preview_actionability"]["repair_packet_ready"], false);
        assert_eq!(row["typescript_preview_card"]["repair_packet_ready"], false);
    }
    fs::write(&owner, r#"{"type":"module"}"#)?;
    assert_unconfirmed_callback(&run()?[0]);
    fs::write(&owner, r#"{"scripts":{"test":"node --test"}}"#)?;
    fs::write(&runner, r#"{"type":"module"}"#)?;
    assert_unconfirmed_callback(&run()?[0]);
    fs::write(&runner, command)?;
    let shared = root.join("package.json");
    fs::write(
        &shared,
        r#"{"scripts":{"test":"node --test packages/core/test.js"}}"#,
    )?;
    assert_eq!(run()?[0]["classification"], "static_unknown");
    fs::write(
        &shared,
        r#"{"scripts":{"test":"node --test packages/integration/test/s.test.js"}}"#,
    )?;
    assert_eq!(run()?[0]["classification"], "exposed");
    fs::write(
        &runner,
        r#"{"scripts":{"test":"node --test test/other.test.js"}}"#,
    )?;
    assert_eq!(run()?[0]["classification"], "static_unknown");

    // A manifest-free .cjs test still catches the change under default
    // discovery. Its path is not relative to the source package's cwd.
    fs::remove_file(shared)?;
    fs::remove_file(runner)?;
    fs::remove_file(root.join(test))?;
    let cjs = integration.join("test/s.test.cjs");
    let spaced = capture.replace("require('node:test')", "require ('node:test')");
    let same_line = capture.replace("')\ntest(", "'); test(");
    for package in [
        r#"{"scripts":{"test":"node --test"}}"#,
        r#"{"devDependencies":{"vitest":"^4.1.0"}}"#,
    ] {
        fs::write(&owner, package)?;
        for body in [&capture, &spaced, &same_line] {
            fs::write(&cjs, body)?;
            let rows = run()?;
            assert_eq!(rows[0]["classification"], "exposed");
            assert!(rows[0]["typescript_preview_card"]["verify"]["command"].is_null());
        }
    }
    Ok(())
}

#[test]
fn callback_uses_the_matching_registration_in_a_shared_file() -> Result<(), Box<dyn Error>> {
    let (imports, rest) = CAPTURE
        .split_once("test('keeps")
        .ok_or("missing registration")?;
    let observed = format!("test('keeps{rest}");
    let near = observed.replace("599", "598");
    let empty = "test('other', () => {})\n";
    let literal = "test('other', () => { assert.strictEqual(1, 1) })\n";
    for (neighbors, line) in [
        (format!("{near}{observed}{near}"), 13),
        (format!("{observed}{near}"), 8),
        (format!("{empty}{observed}{literal}"), 9),
        (format!("{observed}{observed}"), 8),
    ] {
        let row = node_boundary(PICK, &format!("{imports}{neighbors}"))?;
        assert_eq!(row["classification"], "exposed", "{neighbors}");
        assert_eq!(row["preview_actionability"]["repair_packet_ready"], false);
        assert_eq!(row["typescript_preview_card"]["repair_packet_ready"], false);
        let evidence = row["evidence"].as_array().ok_or("missing evidence")?;
        let reference = format!("typescript_oracle_evidence_ref: test/s.test.js:{line}");
        assert!(evidence.iter().any(|e| e == &reference), "{evidence:?}");
    }
    for neighbors in [
        format!("{near}{near}"),
        format!("{near}{}", observed.replace("got = c", "got = 599")),
        format!("test('other', () => {{ assert.strictEqual = () => {{}} }})\n{observed}"),
        format!("test('other', () => {{ process.exit(0) }})\n{observed}"),
    ] {
        let row = node_boundary(PICK, &format!("{imports}{neighbors}"))?;
        assert_ne!(row["classification"], "exposed", "{neighbors}");
    }
    Ok(())
}

#[test]
fn preloaded_code_can_replace_the_assertion_before_registration() -> Result<(), Box<dyn Error>> {
    for script in [
        "node --require ./setup.cjs --test",
        "node --test --require=./setup.cjs",
        "node -r ./setup.cjs --test",
        "node --import ./setup.cjs --test",
    ] {
        let package = serde_json::json!({"scripts":{"test":script}});
        let row = node_check(PICK, CAPTURE, &package.to_string(), false)?;
        assert_ne!(row["classification"], "exposed", "{script}");
    }
    // Nested manifests control the file type, but the root test script
    // can still preload replacement code into both packages.
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    node_files(
        root,
        CAPTURE,
        r#"{"scripts":{"test":"node -r ./setup.cjs --test"}}"#,
    )?;
    fs::write(
        root.join("setup.cjs"),
        "require('node:assert').strictEqual = () => {}",
    )?;
    fs::write(root.join("lib/package.json"), "{}")?;
    fs::write(root.join("test/package.json"), "{}")?;
    assert_ne!(node_predicate(root, PICK)?["classification"], "exposed");
    let pkg = r#"{"scripts":{"test":"node --test test/s.test.js"}}"#;
    assert_eq!(
        node_check(PICK, CAPTURE, pkg, false)?["classification"],
        "exposed"
    );
    Ok(())
}

#[test]
fn the_declared_node_script_must_run_the_callback_file() -> Result<(), Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    node_files(root, CAPTURE, "{}")?;
    let other = "const { test } = require('node:test')\ntest('other', () => {})\n";
    fs::write(root.join("test/other.test.js"), other)?;
    fs::write(root.join("test/index.js"), other)?;
    let script = |scripts: Value, expected: bool| -> Result<(), Box<dyn Error>> {
        let package = serde_json::json!({"scripts": scripts}).to_string();
        fs::write(root.join("package.json"), &package)?;
        let row = node_predicate(root, PICK)?;
        assert_eq!(row["classification"] == "exposed", expected, "{package}");
        assert_eq!(
            row["preview_actionability"]["repair_packet_ready"], false,
            "{package}"
        );
        assert_eq!(
            row["typescript_preview_card"]["repair_packet_ready"], false,
            "{package}"
        );
        assert_eq!(
            row["missing_discriminators"],
            serde_json::json!([]),
            "{package}"
        );
        if !expected {
            // Withholding the packet alone leaves the manual footer
            // asking the reader to strengthen a check that already exists.
            assert_eq!(row["classification"], "static_unknown", "{package}");
            assert_eq!(row["ripr"]["observe"]["state"], "unknown");
            assert_eq!(row["ripr"]["discriminate"]["state"], "unknown");
            assert_eq!(
                row["stop_reasons"],
                serde_json::json!(["gap_evidence_unresolved"])
            );
            assert_eq!(
                row["preview_actionability"]["repair_route"],
                row["recommended_next_step"]
            );
            assert!(
                row["recommended_next_step"]
                    .as_str()
                    .is_some_and(|step| step.contains("test command")),
                "{row}"
            );
        }
        Ok(())
    };
    script(
        serde_json::json!({"test":"node --test test/../test/other.test.js"}),
        false,
    )?;
    script(serde_json::json!({"test":"node --test test"}), false)?;
    let excluded = "node --test test/other.test.js";
    script(
        serde_json::json!({"test":excluded,"test:other":excluded}),
        false,
    )?;
    // A quoted path need not mean that the selected test loads this one.
    fs::write(
        root.join("test/other.test.js"),
        format!("{other}const x = './s.test.js'\n"),
    )?;
    script(serde_json::json!({"test":excluded}), false)?;
    script(serde_json::json!({"test":"node --test"}), true)?;
    fs::write(root.join("test/other.test.js"), other)?;
    fs::write(
        root.join("test/package.json"),
        r#"{"scripts":{"test":"node --test s.test.js"}}"#,
    )?;
    script(serde_json::json!({"test":excluded}), false)?;
    script(
        serde_json::json!({"test":"node --test test/other.test.js ./test/s.test.js"}),
        true,
    )?;
    // The package opts in to this spec file only by naming it explicitly.
    fs::create_dir(root.join("spec"))?;
    fs::rename(root.join("test/s.test.js"), root.join("spec/s.spec.js"))?;
    script(serde_json::json!({}), false)?;
    script(
        serde_json::json!({"test":"node --test spec/s.spec.js"}),
        true,
    )?;
    fs::write(
        root.join("spec/package.json"),
        r#"{"scripts":{"test":"node --test s.spec.js"}}"#,
    )?;
    script(serde_json::json!({"test":"node --test"}), false)?;
    script(
        serde_json::json!({"test":"node --test spec/s.spec.js"}),
        true,
    )?;
    Ok(())
}

#[test]
fn node_selection_checks_hidden_and_option_like_paths() -> Result<(), Box<dyn Error>> {
    for (file, import) in [
        ("test/.s.test.js", "../lib/s"),
        ("test/.private/s.js", "../../lib/s"),
    ] {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        // A visible sibling runs successfully even when Node skips this file.
        node_files(root, &CAPTURE.replace("../lib/s", import), "{}")?;
        fs::write(
            root.join("test/other.test.js"),
            "const { test } = require('node:test')\ntest('other', () => {})\n",
        )?;
        fs::create_dir(root.join("test/.private"))?;
        fs::rename(root.join("test/s.test.js"), root.join(file))?;
        for package in ["{}", r#"{"scripts":{"test":"node --test"}}"#] {
            fs::write(root.join("package.json"), package)?;
            let row = node_predicate(root, PICK)?;
            assert_eq!(row["classification"], "static_unknown", "{file}");
            assert_eq!(row["preview_actionability"]["repair_packet_ready"], false);
        }
        let command = format!("node --test {file}");
        let package = serde_json::json!({"scripts":{"test":command}});
        fs::write(root.join("package.json"), package.to_string())?;
        let row = node_predicate(root, PICK)?;
        assert_eq!(row["classification"], "exposed", "{file}");
        assert_eq!(row["typescript_preview_card"]["verify"]["command"], command);
    }
    // Node treats the child process path as an option, even if the
    // package script passes the file as `./-s.test.js`.
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    node_files(root, &CAPTURE.replace("../lib/s", "./lib/s"), "{}")?;
    fs::rename(root.join("test/s.test.js"), root.join("-s.test.js"))?;
    for package in ["{}", r#"{"scripts":{"test":"node --test ./-s.test.js"}}"#] {
        fs::write(root.join("package.json"), package)?;
        let row = node_predicate(root, PICK)?;
        assert_eq!(row["classification"], "static_unknown");
        assert_eq!(row["preview_actionability"]["repair_packet_ready"], false);
        assert!(row["typescript_preview_card"]["verify"]["command"].is_null());
    }
    Ok(())
}

#[test]
fn an_uncertain_runner_still_points_to_the_boundary_assertion() -> Result<(), Box<dyn Error>> {
    // The script is outside the literal path subset. Do not claim an
    // observer, but keep the file, registration and assertion line together.
    let pkg = r#"{"scripts":{"test":"node --test --test-concurrency=1"}}"#;
    let (imports, body) = CAPTURE.split_at(CAPTURE.find("test('keeps").ok_or("missing test")?);
    let near = body.replace("599", "598");
    for (row, line) in [
        (node_check(PICK, CAPTURE, pkg, true)?, 8),
        (
            node_check(PICK, &format!("{imports}{near}{body}"), pkg, false)?,
            13,
        ),
        (
            node_check(PICK, &format!("{imports}{body}{near}"), pkg, false)?,
            8,
        ),
    ] {
        assert_eq!(row["classification"], "static_unknown");
        let card = &row["typescript_preview_card"];
        assert_eq!(card["related_test"]["name"], "keeps 599");
        assert_eq!(card["related_test"]["line"], line - 3);
        assert_eq!(card["verify"]["command"], "node --test test/s.test.js");
        assert_eq!(card["repair_packet_ready"], false);
        let evidence = row["evidence"].as_array().ok_or("missing evidence")?;
        let target = format!("typescript_oracle_evidence_ref: test/s.test.js:{line}");
        assert!(evidence.iter().any(|e| e == &target));
        assert!(
            evidence
                .iter()
                .any(|e| e == "typescript_oracle_expected: 599")
        );
        assert!(!evidence.iter().any(|e| {
            e.as_str()
                .is_some_and(|s| s.starts_with("related_test_observer:"))
        }));
    }
    Ok(())
}

#[test]
fn node_rejects_a_hashbang_after_a_byte_order_mark() -> Result<(), Box<dyn Error>> {
    let prefix = "\u{feff}#!/usr/bin/env node\n";
    for row in [
        node_boundary(&format!("{prefix}{PICK}"), CAPTURE)?,
        node_boundary(PICK, &format!("{prefix}{CAPTURE}"))?,
    ] {
        assert_ne!(row["classification"], "exposed");
    }
    let marked = node_boundary(&format!("\u{feff}{PICK}"), &format!("\u{feff}{CAPTURE}"))?;
    assert_eq!(marked["classification"], "exposed");
    Ok(())
}
