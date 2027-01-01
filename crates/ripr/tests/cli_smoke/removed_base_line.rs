//! #15335: a finding on removed code reports its old-file line.
//!
//! Each scenario removes two statements below a two-line shift, so both
//! removed lines share one current-file position (4) and differ only in
//! their old-file lines (2 and 3).
use super::{run_command, unique_external_workspace};
use serde_json::Value;
use std::path::Path;

struct FixtureCleanup<'a>(&'a Path);

impl Drop for FixtureCleanup<'_> {
    fn drop(&mut self) {
        // Unwinding stays bounded; a leftover directory fails nothing here.
        let _ = std::fs::remove_dir_all(self.0);
    }
}

struct Scenario<'a> {
    label: &'a str,
    files: &'a [(&'a str, &'a str)],
    diff: &'a str,
    /// The two removed statements, trimmed, in old-file order.
    removed: [&'a str; 2],
}

/// Runs `ripr check` over the scenario and returns `(json, human, human_full)`.
fn check(scenario: &Scenario<'_>) -> Result<(Value, String, String), Box<dyn std::error::Error>> {
    let root = unique_external_workspace(scenario.label)?;
    let _cleanup = FixtureCleanup(&root);
    for (path, text) in scenario.files {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(file, text)?;
    }
    std::fs::write(root.join("change.diff"), scenario.diff)?;
    let json = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--root", ".", "--diff", "change.diff", "--json"],
    )?;
    assert!(json.status.success(), "{json:?}");
    let human = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--root", ".", "--diff", "change.diff"],
    )?;
    assert!(human.status.success(), "{human:?}");
    let full = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &[
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "human-full",
        ],
    )?;
    assert!(full.status.success(), "{full:?}");
    Ok((
        serde_json::from_slice(&json.stdout)?,
        String::from_utf8(human.stdout)?,
        String::from_utf8(full.stdout)?,
    ))
}

fn assert_old_lines(scenario: &Scenario<'_>) -> Result<(), Box<dyn std::error::Error>> {
    let (report, human, full) = check(scenario)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert!(!findings.is_empty(), "{report}");
    for finding in findings {
        assert_eq!(finding["source_currentness"], "base_deleted", "{finding}");
        // The location is the shared current-file position, not an old line.
        assert_eq!(finding["probe"]["line"], 4, "{finding}");
        let expression = finding["probe"]["expression"]
            .as_str()
            .ok_or("missing expression")?
            .trim();
        let expected = match scenario.removed.iter().position(|text| *text == expression) {
            Some(index) => index as u64 + 2,
            None => return Err(format!("unexpected removed expression: {finding}").into()),
        };
        assert_eq!(finding["base_line"], expected, "{finding}");
    }
    for (index, text) in scenario.removed.iter().enumerate() {
        let row = format!("(old line {}) `{text}`", index + 2);
        assert!(human.contains(&row), "missing `{row}` in:\n{human}");
    }
    assert!(!human.contains("(current line "), "{human}");
    // human-full: each removed finding's `source:` line names its old line.
    for old_line in [2, 3] {
        let source = format!(
            "  source:  base_deleted \u{2014} base-side evidence, not a candidate edit target (old line {old_line})\n"
        );
        assert!(full.contains(&source), "`{source}` in:\n{full}");
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
#[test]
fn rust_removed_statements_report_their_old_lines() -> Result<(), Box<dyn std::error::Error>> {
    assert_old_lines(&Scenario {
        label: "removed-base-line-rust",
        files: &[
            (
                "Cargo.toml",
                "[package]\nname = \"removed_base_line\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
            ),
            (
                "src/lib.rs",
                "// shifted\n// twice\npub fn settle(total: i32, log: &mut Vec<i32>) -> i32 {\n    total + 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn settles() {\n        let mut log = Vec::new();\n        assert_eq!(super::settle(1, &mut log), 2);\n    }\n}\n",
            ),
        ],
        diff: "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -0,0 +1,2 @@\n+// shifted\n+// twice\n@@ -2,2 +3,0 @@\n-    log.push(total);\n-    log.push(total * 2);\n",
        removed: ["log.push(total);", "log.push(total * 2);"],
    })
}

/// #18014: a removed line in a renamed file is named with the old path on every
/// surface that prints or carries its old line, in each language. The same
/// change with no stated rename is the control: no old path anywhere.
fn assert_old_file(
    label: &str,
    files: &[(&str, &str)],
    (old, new): (&str, &str),
    hunk: &str,
    removed: [&str; 2],
) -> Result<(), Box<dyn std::error::Error>> {
    let header = format!("diff --git a/{old} b/{new}\n");
    let rename = format!("similarity index 70%\nrename from {old}\nrename to {new}\n");
    let body = format!("--- a/{old}\n+++ b/{new}\n{hunk}");
    for stated in [true, false] {
        let diff = if stated {
            format!("{header}{rename}{body}")
        } else {
            format!("{header}{body}")
        };
        let (report, human, full) = check(&Scenario {
            label,
            files,
            diff: &diff,
            removed,
        })?;
        let findings = report["findings"].as_array().ok_or("missing findings")?;
        assert!(!findings.is_empty(), "{report}");
        for finding in findings {
            assert_eq!(finding["source_currentness"], "base_deleted", "{finding}");
            assert!(finding["base_line"].is_u64(), "{finding}");
            // Only the Rust adapter writes the path with a leading `./`.
            let file = finding["probe"]["file"].as_str().ok_or("missing file")?;
            assert_eq!(file.trim_start_matches("./"), new, "{finding}");
            let expected = stated.then_some(old);
            assert_eq!(finding["base_file"].as_str(), expected, "{finding}");
        }
        for line in [2, 3] {
            let text = if stated {
                format!("(old line {line} of `{old}`)")
            } else {
                format!("(old line {line})")
            };
            assert!(human.contains(&text), "missing `{text}` in:\n{human}");
            assert!(full.contains(&text), "missing `{text}` in:\n{full}");
        }
        assert_eq!(human.contains(old), stated, "{human}");
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
#[test]
fn rust_removed_statement_in_a_renamed_file_names_the_old_file()
-> Result<(), Box<dyn std::error::Error>> {
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"removed_base_file\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", "pub mod settle;\n"),
        (
            "src/settle.rs",
            "// shifted\n// twice\npub fn settle(total: i32, log: &mut Vec<i32>) -> i32 {\n    total + 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn settles() {\n        let mut log = Vec::new();\n        assert_eq!(super::settle(1, &mut log), 2);\n    }\n}\n",
        ),
    ];
    let hunk = "@@ -0,0 +1,2 @@\n+// shifted\n+// twice\n@@ -2,2 +3,0 @@\n-    log.push(total);\n-    log.push(total * 2);\n";
    assert_old_file(
        "removed-base-file-rust",
        &files,
        ("src/ledger.rs", "src/settle.rs"),
        hunk,
        ["log.push(total);", "log.push(total * 2);"],
    )?;

    // The context packet carries the same two fields as check JSON.
    let root = unique_external_workspace("removed-base-file-context")?;
    let _cleanup = FixtureCleanup(&root);
    std::fs::create_dir_all(root.join("src"))?;
    for (path, text) in files {
        std::fs::write(root.join(path), text)?;
    }
    std::fs::write(
        root.join("change.diff"),
        format!(
            "diff --git a/src/ledger.rs b/src/settle.rs\nsimilarity index 70%\nrename from src/ledger.rs\nrename to src/settle.rs\n--- a/src/ledger.rs\n+++ b/src/settle.rs\n{hunk}"
        ),
    )?;
    let scope = ["--root", ".", "--diff", "change.diff"];
    let check = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &[&["check"], &scope[..], &["--json"]].concat(),
    )?;
    let report: Value = serde_json::from_slice(&check.stdout)?;
    let id = report["findings"][0]["id"].as_str().ok_or("missing id")?;
    let context = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &[&["context"], &scope[..], &["--at", id]].concat(),
    )?;
    assert!(context.status.success(), "{context:?}");
    let packet: Value = serde_json::from_slice(&context.stdout)?;
    assert_eq!(packet["base_file"], "src/ledger.rs", "{packet}");
    assert_eq!(
        packet["base_line"], report["findings"][0]["base_line"],
        "{packet}"
    );
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_removed_statement_in_a_renamed_file_names_the_old_file()
-> Result<(), Box<dyn std::error::Error>> {
    assert_old_file(
        "removed-base-file-python",
        &[
            ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
            ("src/shop/__init__.py", ""),
            (
                "src/shop/pricing.py",
                "# shifted\n# twice\ndef discount(total, percent):\n    return total - total * percent / 100\n",
            ),
            (
                "tests/test_pricing.py",
                "from shop.pricing import discount\n\n\ndef test_discount_takes_ten_percent():\n    assert discount(200, 10) == 180\n",
            ),
        ],
        ("src/shop/rates.py", "src/shop/pricing.py"),
        "@@ -0,0 +1,2 @@\n+# shifted\n+# twice\n@@ -2,2 +3,0 @@\n-    if percent < 0:\n-        raise ValueError(\"percent must not be negative\")\n",
        [
            "if percent < 0:",
            "raise ValueError(\"percent must not be negative\")",
        ],
    )
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_removed_statement_in_a_renamed_file_names_the_old_file()
-> Result<(), Box<dyn std::error::Error>> {
    assert_old_file(
        "removed-base-file-typescript",
        &[
            ("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n"),
            (
                "package.json",
                "{\n  \"name\": \"removed-base-file\",\n  \"private\": true,\n  \"type\": \"module\"\n}\n",
            ),
            (
                "src/total.ts",
                "// shifted\n// twice\nexport function total(values: number[], log: number[]): number {\n  return values.length;\n}\n",
            ),
            (
                "tests/total.test.ts",
                "import assert from \"node:assert/strict\";\nimport { test } from \"node:test\";\nimport { total } from \"../src/total.ts\";\n\ntest(\"total\", () => {\n  assert.strictEqual(total([1, 2], []), 2);\n});\n",
            ),
        ],
        ("src/sum.ts", "src/total.ts"),
        "@@ -0,0 +1,2 @@\n+// shifted\n+// twice\n@@ -2,2 +3,0 @@\n-  log.push(values.length);\n-  log.push(values.length * 2);\n",
        ["log.push(values.length);", "log.push(values.length * 2);"],
    )
}

/// Two removed lines with the same text each name their own old line by hunk
/// position (#18014); the unit control keeps the withholding where the
/// position does not determine the pairing.
#[cfg(feature = "lang-rust")]
#[test]
fn rust_identical_removed_statements_name_their_own_old_lines()
-> Result<(), Box<dyn std::error::Error>> {
    let (report, human, full) = check(&Scenario {
        label: "removed-base-line-rust-twins",
        files: &[
            (
                "Cargo.toml",
                "[package]\nname = \"removed_base_line\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
            ),
            (
                "src/lib.rs",
                "pub fn settle(total: i32, log: &mut Vec<i32>) -> i32 {\n    total + 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn settles() {\n        let mut log = Vec::new();\n        assert_eq!(super::settle(1, &mut log), 2);\n    }\n}\n",
            ),
        ],
        diff: "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,2 +1,0 @@\n-    log.push(total);\n-    log.push(total);\n",
        removed: ["log.push(total);", "log.push(total);"],
    })?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert!(!findings.is_empty(), "{report}");
    let mut lines = Vec::new();
    for finding in findings {
        assert_eq!(finding["source_currentness"], "base_deleted", "{finding}");
        lines.push(finding["base_line"].as_u64());
    }
    lines.sort_unstable();
    lines.dedup();
    assert_eq!(lines, vec![Some(2), Some(3)], "{report}");
    assert!(human.contains("(old line 2)"), "{human}");
    assert!(human.contains("(old line 3)"), "{human}");
    assert!(
        full.contains(
            "  source:  base_deleted \u{2014} base-side evidence, not a candidate edit target (old line 2)\n"
        ),
        "{full}"
    );
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_removed_statements_report_their_old_lines() -> Result<(), Box<dyn std::error::Error>> {
    assert_old_lines(&Scenario {
        label: "removed-base-line-python",
        files: &[
            ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
            ("src/shop/__init__.py", ""),
            (
                "src/shop/pricing.py",
                "# shifted\n# twice\ndef discount(total, percent):\n    return total - total * percent / 100\n",
            ),
            (
                "tests/test_pricing.py",
                "from shop.pricing import discount\n\n\ndef test_discount_takes_ten_percent():\n    assert discount(200, 10) == 180\n",
            ),
        ],
        diff: "diff --git a/src/shop/pricing.py b/src/shop/pricing.py\n--- a/src/shop/pricing.py\n+++ b/src/shop/pricing.py\n@@ -0,0 +1,2 @@\n+# shifted\n+# twice\n@@ -2,2 +3,0 @@\n-    if percent < 0:\n-        raise ValueError(\"percent must not be negative\")\n",
        removed: [
            "if percent < 0:",
            "raise ValueError(\"percent must not be negative\")",
        ],
    })
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_removed_statements_report_their_old_lines() -> Result<(), Box<dyn std::error::Error>>
{
    assert_old_lines(&Scenario {
        label: "removed-base-line-typescript",
        files: &[
            ("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n"),
            (
                "package.json",
                "{\n  \"name\": \"removed-base-line\",\n  \"private\": true,\n  \"type\": \"module\"\n}\n",
            ),
            (
                "src/total.ts",
                "// shifted\n// twice\nexport function total(values: number[], log: number[]): number {\n  return values.length;\n}\n",
            ),
            (
                "tests/total.test.ts",
                "import assert from \"node:assert/strict\";\nimport { test } from \"node:test\";\nimport { total } from \"../src/total.ts\";\n\ntest(\"total\", () => {\n  assert.strictEqual(total([1, 2], []), 2);\n});\n",
            ),
        ],
        diff: "diff --git a/src/total.ts b/src/total.ts\n--- a/src/total.ts\n+++ b/src/total.ts\n@@ -0,0 +1,2 @@\n+// shifted\n+// twice\n@@ -2,2 +3,0 @@\n-  log.push(values.length);\n-  log.push(values.length * 2);\n",
        removed: ["log.push(values.length);", "log.push(values.length * 2);"],
    })
}

/// #18014: the context packet of a removed-code finding carries the same
/// `base_line` as check JSON and leaves `probe.line` at the current-file
/// position; a candidate-current finding's packet has no `base_line` key.
#[cfg(feature = "lang-rust")]
#[test]
fn rust_context_packet_carries_the_old_line_of_removed_code()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_external_workspace("removed-base-line-context")?;
    let _cleanup = FixtureCleanup(&root);
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"removed_base_line\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )?;
    std::fs::write(
        root.join("src/lib.rs"),
        "// shifted\n// twice\npub fn settle(total: i32, log: &mut Vec<i32>) -> i32 {\n    total + 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn settles() {\n        let mut log = Vec::new();\n        assert_eq!(super::settle(1, &mut log), 2);\n    }\n}\n",
    )?;
    std::fs::write(
        root.join("change.diff"),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -0,0 +1,2 @@\n+// shifted\n+// twice\n@@ -2,2 +3,0 @@\n-    log.push(total);\n-    log.push(total * 2);\n",
    )?;
    let check = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--root", ".", "--diff", "change.diff", "--json"],
    )?;
    assert!(check.status.success(), "{check:?}");
    let report: Value = serde_json::from_slice(&check.stdout)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert!(!findings.is_empty(), "{report}");
    let mut seen = Vec::new();
    for finding in findings {
        let id = finding["id"].as_str().ok_or("missing id")?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &[
                "context",
                "--root",
                ".",
                "--diff",
                "change.diff",
                "--at",
                id,
            ],
        )?;
        assert!(output.status.success(), "{output:?}");
        let packet: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(packet["source_currentness"], "base_deleted", "{packet}");
        assert_eq!(packet["probe"]["line"], 4, "{packet}");
        assert_eq!(packet["base_line"], finding["base_line"], "{packet}");
        seen.push(packet["base_line"].as_u64().ok_or("missing base_line")?);
    }
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, vec![2, 3]);
    Ok(())
}

/// Control for #18014: the packet of a candidate-current finding keeps the
/// ordinary shape, with no `base_line` key.
#[cfg(feature = "lang-rust")]
#[test]
fn rust_context_packet_of_added_code_has_no_base_line() -> Result<(), Box<dyn std::error::Error>> {
    let root = unique_external_workspace("removed-base-line-context-control")?;
    let _cleanup = FixtureCleanup(&root);
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"removed_base_line\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn settle(total: i32) -> i32 {\n    total + 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn settles() {\n        assert_eq!(super::settle(1), 2);\n    }\n}\n",
    )?;
    std::fs::write(
        root.join("change.diff"),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    total + 2\n+    total + 1\n",
    )?;
    let check = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--root", ".", "--diff", "change.diff", "--json"],
    )?;
    assert!(check.status.success(), "{check:?}");
    let report: Value = serde_json::from_slice(&check.stdout)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert!(!findings.is_empty(), "{report}");
    for finding in findings {
        let id = finding["id"].as_str().ok_or("missing id")?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &[
                "context",
                "--root",
                ".",
                "--diff",
                "change.diff",
                "--at",
                id,
            ],
        )?;
        assert!(output.status.success(), "{output:?}");
        let packet: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(
            packet["source_currentness"], "candidate_current",
            "{packet}"
        );
        assert!(packet.get("base_line").is_none(), "{packet}");
    }
    Ok(())
}

/// #18014: two identical removed lines in one run each report their own old
/// line by hunk position; the third, distinct line keeps its own, and no
/// identical line shares a `base_line` with its twin.
#[cfg(feature = "lang-rust")]
#[test]
fn rust_identical_removed_lines_each_report_their_own_old_line()
-> Result<(), Box<dyn std::error::Error>> {
    let root = unique_external_workspace("removed-base-line-identical")?;
    let _cleanup = FixtureCleanup(&root);
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"removed_base_line\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )?;
    std::fs::write(
        root.join("src/lib.rs"),
        "// shifted\n// twice\npub fn settle(total: i32, log: &mut Vec<i32>) -> i32 {\n    total + 1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn settles() {\n        let mut log = Vec::new();\n        assert_eq!(super::settle(1, &mut log), 2);\n    }\n}\n",
    )?;
    std::fs::write(
        root.join("change.diff"),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -0,0 +1,2 @@\n+// shifted\n+// twice\n@@ -2,3 +3,0 @@\n-    log.push(total);\n-    log.push(total);\n-    log.push(total * 2);\n",
    )?;
    let check = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--root", ".", "--diff", "change.diff", "--json"],
    )?;
    assert!(check.status.success(), "{check:?}");
    let report: Value = serde_json::from_slice(&check.stdout)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    // Group by probe family: each family's twins must take lines 2 and 3,
    // whatever order the findings arrive in.
    let mut identical: std::collections::BTreeMap<String, Vec<Option<u64>>> =
        std::collections::BTreeMap::new();
    let mut distinct = Vec::new();
    for finding in findings {
        let line = finding["base_line"].as_u64();
        match finding["probe"]["expression"].as_str() {
            Some("log.push(total);") => {
                let family = finding["probe"]["family"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                identical.entry(family).or_default().push(line);
            }
            Some("log.push(total * 2);") => distinct.push(line),
            other => return Err(format!("unexpected finding {other:?}: {finding}").into()),
        }
    }
    assert!(!identical.is_empty(), "{report}");
    for (family, lines) in &mut identical {
        lines.sort_unstable();
        assert_eq!(lines, &vec![Some(2), Some(3)], "{family}: {report}");
    }
    assert!(distinct.iter().all(|line| *line == Some(4)), "{distinct:?}");
    Ok(())
}
