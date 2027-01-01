//! RIPR-SPEC-0243 rule 4 / #17989: a change of the thrown built-in error
//! class alone keeps the message, so an assertion that reads only the message
//! passes on both versions and is not an exact error check for that change.
//!
//! #19522: one-line exported owners skip the changed throw by file line, not
//! line text, so a `{ message: ... }` pin is not blocked by a false other site.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const RANGE: &str = r#"    throw new RangeError("negative value");"#;
const TYPE: &str = r#"    throw new TypeError("negative value");"#;
const RANGE_OTHER_MESSAGE: &str = r#"    throw new RangeError("below zero");"#;
const TYPE_OTHER_MESSAGE: &str = r#"    throw new TypeError("below zero");"#;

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

fn ripr_check_json(root: &Path) -> Result<Value, String> {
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
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

/// One seeded change of the owner's throw line and the test body read
/// against it.
struct Case<'a> {
    old_throw: &'a str,
    new_throw: &'a str,
    asynchronous: bool,
    body: &'a str,
}

impl Case<'_> {
    fn head(&self) -> &'static str {
        if self.asynchronous {
            "export async function check(n: number): Promise<number> {"
        } else {
            "export function check(n: number): number {"
        }
    }

    fn owner(&self) -> String {
        format!(
            "{}\n  if (n < 0) {{\n{}\n  }}\n  return n;\n}}\n",
            self.head(),
            self.new_throw
        )
    }

    fn diff(&self) -> String {
        format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,6 +1,6 @@\n {}\n   if (n < 0) {{\n-{}\n+{}\n   }}\n   return n;\n }}\n",
            self.head(),
            self.old_throw,
            self.new_throw
        )
    }

    fn workspace(&self, owner: &str, diff: &str) -> Result<Workspace, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-error-class-only-{}-{}",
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
        assert_ne!(
            self.old_throw, self.new_throw,
            "the seeded change must differ"
        );
        write_file(root, "src/m.ts", owner)?;
        write_file(
            root,
            "test/m.test.ts",
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ check }} from '../src/m';\nit('t', async () => {{\n  {}\n}});\n",
                self.body
            ),
        )?;
        write_file(root, "change.diff", diff)?;
        Ok(workspace)
    }

    fn report(&self, owner: &str, diff: &str) -> Result<Value, String> {
        let workspace = self.workspace(owner, diff)?;
        ripr_check_json(&workspace.0)
    }

    /// The finding's class and the oracle kind its verdict was read from.
    fn read(&self) -> Result<(String, String), String> {
        let report = self.report(&self.owner(), &self.diff())?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("missing findings: {report}"))?;
        assert_eq!(findings.len(), 1, "one changed owner: {report}");
        let finding = findings.first().ok_or("missing finding")?;
        // Fixture construction: the changed statement is the throw on line 3
        // and the one test relates to the owner by a direct call.
        assert_eq!(finding["probe"]["family"], "error_path", "{finding}");
        assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
        assert_eq!(finding["probe"]["line"], 3, "{finding}");
        let related = finding["related_tests"]
            .as_array()
            .ok_or_else(|| format!("missing related tests: {finding}"))?;
        assert_eq!(related.len(), 1, "{finding}");
        assert_eq!(
            related[0]["relation_reason"], "direct_owner_call",
            "{finding}"
        );
        // The related test keeps its extracted kind; the verdict's own
        // reading of it is the observation line of the evidence path.
        assert_eq!(
            related[0]["oracle_kind"], "exact_error_variant",
            "{finding}"
        );
        let observation = finding["evidence_path"]
            .as_array()
            .and_then(|path| {
                path.iter()
                    .filter_map(Value::as_str)
                    .find(|line| line.starts_with("observation "))
            })
            .ok_or_else(|| format!("missing observation line: {finding}"))?;
        let kind = ["broad_error", "exact_error_variant"]
            .into_iter()
            .find(|kind| observation.contains(&format!("`{kind}`")))
            .ok_or_else(|| format!("unread observation line: {observation}"))?;
        let class = finding["classification"]
            .as_str()
            .ok_or_else(|| format!("missing class: {finding}"))?;
        Ok((class.to_string(), kind.to_string()))
    }
}

fn class_only(body: &str) -> Case<'_> {
    Case {
        old_throw: RANGE,
        new_throw: TYPE,
        asynchronous: false,
        body,
    }
}

fn class_only_async(body: &str) -> Case<'_> {
    Case {
        asynchronous: true,
        ..class_only(body)
    }
}

fn weak() -> (String, String) {
    ("weakly_exposed".to_string(), "broad_error".to_string())
}

fn exact() -> (String, String) {
    ("exposed".to_string(), "exact_error_variant".to_string())
}

#[test]
fn a_class_only_assertion_names_the_message_it_leaves_unpinned() -> Result<(), String> {
    let case = Case {
        old_throw: TYPE,
        new_throw: r#"    throw new TypeError("a == b");"#,
        asynchronous: false,
        body: "expect(() => check(-1)).toThrow(TypeError);",
    };
    let owner = format!("{}\n{}\n}}\n", case.head(), case.new_throw);
    let diff = format!(
        "--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n {}\n-{}\n+{}\n }}\n",
        case.head(),
        case.old_throw,
        case.new_throw,
    );
    let report = case.report(&owner, &diff)?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "weakly_exposed", "{report}");
    assert_eq!(finding["probe"]["family"], "error_path");
    let row = &finding["related_tests"][0];
    assert_eq!(row["oracle_kind"], "exact_error_variant");
    assert_eq!(row["oracle_strength"], "strong");
    assert_eq!(row["miss"], "missing_exact_assertion", "{row}");
    assert_eq!(
        row["why"],
        r#"no assertion pins `throws TypeError matching "a == b"`"#
    );
    // The guarded fixture has the same class-only check but this bounded
    // rule cannot confirm that the particular call took the throw branch.
    let guarded = case.report(&case.owner(), &case.diff())?;
    assert!(guarded["findings"][0]["related_tests"][0]["miss"].is_null());
    Ok(())
}

#[test]
fn a_message_assertion_does_not_pin_a_class_only_change() -> Result<(), String> {
    for body in [
        r#"expect(() => check(-1)).toThrow("negative value");"#,
        r#"expect(() => check(-1)).toThrowError("negative value");"#,
        r#"expect(() => check(-1)).toThrow(/^negative value$/);"#,
    ] {
        assert_eq!(class_only(body).read()?, weak(), "{body}");
    }
    for body in [
        r#"await expect(check(-1)).rejects.toThrow("negative value");"#,
        r#"await expect(check(-1)).rejects.toThrow(/^negative value$/);"#,
        r#"await expect(check(-1)).rejects.toMatchObject({ message: "negative value" });"#,
    ] {
        assert_eq!(class_only_async(body).read()?, weak(), "{body}");
    }
    Ok(())
}

#[test]
fn a_class_assertion_still_pins_a_class_only_change() -> Result<(), String> {
    // Control: the pinned class is thrown on the old side only.
    for body in [
        "expect(() => check(-1)).toThrow(RangeError);",
        "expect(() => check(-1)).toThrowError(RangeError);",
    ] {
        assert_eq!(class_only(body).read()?, exact(), "{body}");
    }
    for body in [
        "await expect(check(-1)).rejects.toThrow(RangeError);",
        r#"await expect(check(-1)).rejects.toMatchObject({ name: "RangeError", message: "negative value" });"#,
    ] {
        assert_eq!(class_only_async(body).read()?, exact(), "{body}");
    }
    Ok(())
}

#[test]
fn a_message_assertion_still_pins_a_changed_message() -> Result<(), String> {
    // Control: the message changes, with the class or without it, so the
    // pinned text is on the old side only.
    for new_throw in [RANGE_OTHER_MESSAGE, TYPE_OTHER_MESSAGE] {
        for body in [
            r#"expect(() => check(-1)).toThrow("negative value");"#,
            r#"expect(() => check(-1)).toThrow(/^negative value$/);"#,
        ] {
            let case = Case {
                new_throw,
                ..class_only(body)
            };
            assert_eq!(case.read()?, exact(), "{new_throw} {body}");
        }
    }
    Ok(())
}

/// #19522: one-line export with `node:test` message pin against `parse.mjs`.
struct OneLineExportCase<'a> {
    label: &'a str,
    owner: &'a str,
    diff: &'a str,
    test_body: &'a str,
}

impl OneLineExportCase<'_> {
    fn workspace(&self) -> Result<Workspace, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-one-line-throw-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let workspace = Workspace(root);
        let root = &workspace.0;
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"name":"probe","type":"module","scripts":{"test":"node --test"}}"#,
        )?;
        write_file(root, "src/parse.mjs", self.owner)?;
        write_file(
            root,
            "test/parse.test.mjs",
            &format!(
                "import {{ test }} from 'node:test';\nimport assert from 'node:assert';\nimport {{ parse }} from '../src/parse.mjs';\n\n{}\n",
                self.test_body
            ),
        )?;
        write_file(root, "change.diff", self.diff)?;
        Ok(workspace)
    }

    fn read_classification(&self) -> Result<String, String> {
        let workspace = self.workspace()?;
        let json =
            ripr_check_json(&workspace.0).map_err(|error| format!("{}: {error}", self.label))?;
        json.get("findings")
            .and_then(|findings| findings.as_array())
            .and_then(|findings| findings.first())
            .and_then(|finding| finding.get("classification"))
            .and_then(|class| class.as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("{}: missing finding classification in {json}", self.label))
    }
}

#[test]
fn one_line_export_message_change_reads_exposed_when_the_test_pins_new() -> Result<(), String> {
    let owner = "export function parse() { throw new Error('new'); }\n";
    let diff = "diff --git a/src/parse.mjs b/src/parse.mjs\n--- a/src/parse.mjs\n+++ b/src/parse.mjs\n@@ -1 +1 @@\n-export function parse() { throw new Error('old'); }\n+export function parse() { throw new Error('new'); }\n";
    let test = "test('parse throws new', () => {\n  assert.throws(() => parse(), { message: 'new' });\n});";
    let case = OneLineExportCase {
        label: "exposed-new",
        owner,
        diff,
        test_body: test,
    };
    assert_eq!(case.read_classification()?, "exposed");
    Ok(())
}

#[test]
fn one_line_export_with_two_throws_on_the_line_stays_weak_for_pinned_old() -> Result<(), String> {
    let owner =
        "export function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }\n";
    let diff = "diff --git a/src/parse.mjs b/src/parse.mjs\n--- a/src/parse.mjs\n+++ b/src/parse.mjs\n@@ -1 +1 @@\n-export function parse(a) { if (a) throw new Error('old'); throw new Error('old'); }\n+export function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }\n";
    let test = "test('parse throws old on true', () => {\n  assert.throws(() => parse(true), { message: 'old' });\n});";
    let case = OneLineExportCase {
        label: "weak-duplicate",
        owner,
        diff,
        test_body: test,
    };
    assert_eq!(case.read_classification()?, "weakly_exposed");
    Ok(())
}

/// #22005: a class matcher also accepts instances of its subclasses. A new
/// message can distinguish them only if the constructor passes it through
/// and the old message does not already contain it.
#[test]
fn bare_throw_packets_distinguish_the_previous_error() -> Result<(), String> {
    let classes = r#"export class P extends Error {}
export class Q extends P {}
export class R extends Q {}
export class Generic<T> extends P {}
function tag(e: Error) { e.message = "bad " + e.message; return true; }
export class Tagged extends Error { #tagged = tag(this); }
export class Wrapped extends Error { constructor(text: string) { super("bad " + text); } }
"#;
    for (asynchronous, matcher) in [
        (false, "expect(() => check(-1)).toThrow"),
        (true, "await expect(check(-1)).rejects.toThrow"),
    ] {
        for (old, new, pin) in [
            ("new Q('bad')", "new P('bad')", None),
            (
                "new Q(\n      'bad'\n    )",
                "new P(\n      'bad'\n    )",
                None,
            ),
            ("(new Q('bad'))", "new P('bad')", None),
            ("new Generic<number>('bad')", "new P('bad')", None),
            (
                "new TypeError( 'worse' )",
                "new TypeError('bad')",
                Some("'bad'"),
            ),
            ("new R('bad')", "new P('bad')", None),
            ("new Q('worse')", "new Q('bad')", Some("'bad'")),
            ("new Q('worse')", "new P('bad')", Some("'bad'")),
            ("new Q('bad input here')", "new Q('bad input')", None),
            ("new Wrapped('worse')", "new Wrapped('bad')", None),
            ("new Tagged('worse')", "new Tagged('bad')", None),
            (
                "new TypeError('worse')",
                "new TypeError('bad')",
                Some("'bad'"),
            ),
            (
                "new RangeError('bad')",
                "new TypeError('bad')",
                Some("TypeError"),
            ),
        ] {
            let case = Case {
                old_throw: &format!("    throw {old};"),
                new_throw: &format!("    throw {new};"),
                asynchronous,
                body: &format!("{matcher}();"),
            };
            // Only the constructor line changes, including when its argument
            // is on the next line. A diff must leave that continuation alone.
            let (before, old_tail) = case
                .old_throw
                .split_once('\n')
                .unwrap_or((case.old_throw, ""));
            let (after, new_tail) = case
                .new_throw
                .split_once('\n')
                .unwrap_or((case.new_throw, ""));
            assert_eq!(old_tail, new_tail);
            let diff = format!(
                "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -3 +3 @@\n-{before}\n+{after}\n"
            );
            let report = case.report(&format!("{}{classes}", case.owner()), &diff)?;
            let finding = &report["findings"][0];
            let context = format!("{old} -> {new}, {matcher}");
            assert_eq!(report["summary"]["findings"], 1, "{context}");
            assert_eq!(finding["probe"]["family"], "error_path", "{context}");
            assert_eq!(finding["classification"], "weakly_exposed", "{context}");
            assert_eq!(
                finding["related_tests"][0]["oracle_kind"], "broad_error",
                "{context}"
            );
            assert_eq!(
                finding["typescript_repair_packet"]["assertion_shape"].as_str(),
                pin.map(|arg| format!("{matcher}({arg})")).as_deref(),
                "{context}"
            );
            assert_eq!(
                finding["typescript_repair_packet"].is_null(),
                pin.is_none(),
                "{context}"
            );
            assert_eq!(
                finding["preview_actionability"]["repair_packet_ready"],
                pin.is_some(),
                "{context}"
            );
        }
    }
    Ok(())
}
