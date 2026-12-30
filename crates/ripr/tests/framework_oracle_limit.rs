//! Public-API controls for framework oracles ripr does not evaluate
//! (RIPR-SPEC-0240).
//!
//! A related test that checks the owner through an environment variable it
//! sets, a mockall closure that reads its arguments, an expect-test debug
//! literal, or an insta snapshot of a field no redaction names reads as
//! `static_unknown` under `rust_framework_oracle_unresolved`. Each control
//! below changes one thing about the shape and keeps the gap.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "framework_oracle_limit/insta_settings.rs"]
mod insta_settings;

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-framework-oracle-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"framework-oracle\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A one-line edit of `line` in `src/lib.rs`.
fn diff(line: usize, before: &str, after: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{before}
+{after}
"
    )
}

/// Every finding on `line`: one edit can carry several probes.
fn findings_on(lib: &str, diff: &str, line: usize) -> Result<Vec<Finding>, String> {
    let findings = TempRepo::create(lib, diff)?.findings()?;
    let on_line: Vec<Finding> = findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if on_line.is_empty() {
        return Err(format!("premise: a finding on line {line}"));
    }
    Ok(on_line)
}

const LIMIT: &str = "rust_framework_oracle_unresolved";

fn is_gap(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
    )
}

fn limited(finding: &Finding) -> bool {
    finding.static_limit_kind.map(|kind| kind.as_str()) == Some(LIMIT)
}

/// Some finding on the line carries the limit and none is still a gap.
fn withheld(lib: &str, diff: &str, line: usize, label: &str) -> Result<(), String> {
    let findings = findings_on(lib, diff, line)?;
    if findings.iter().any(is_gap) || !findings.iter().any(limited) {
        return Err(format!(
            "{label}: expected the framework limit, got {:?}",
            findings
                .iter()
                .map(|f| (
                    f.probe.family.as_str(),
                    f.class.as_str(),
                    f.static_limit_kind
                ))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// No finding carries the limit and some finding is still a gap.
fn keeps_gap(lib: &str, diff: &str, line: usize, label: &str) -> Result<(), String> {
    let findings = findings_on(lib, diff, line)?;
    if findings.iter().any(limited) || !findings.iter().any(is_gap) {
        return Err(format!(
            "{label}: expected the gap kept, got {:?}",
            findings
                .iter()
                .map(|f| (
                    f.probe.family.as_str(),
                    f.class.as_str(),
                    f.static_limit_kind
                ))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

fn env_source(owner_read: &str, test_body: &str) -> String {
    format!(
        "pub fn retries() -> u32 {{
    match {owner_read} {{
        Ok(text) => text.parse().unwrap_or(3),
        Err(_) => 1 + 2,
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn retries_read_the_environment() {{
        {test_body}
    }}
}}
"
    )
}

const ENV_EXACT: &str = "std::env::set_var(\"APP_RETRIES\", \"7\");
        assert_eq!(retries(), 7);
        std::env::remove_var(\"APP_RETRIES\");
        assert_eq!(retries(), 3);";

#[test]
fn an_arm_chosen_by_the_environment_is_withheld() -> Result<(), String> {
    let edit = diff(4, "        Err(_) => 3,", "        Err(_) => 1 + 2,");
    withheld(
        &env_source("std::env::var(\"APP_RETRIES\")", ENV_EXACT),
        &edit,
        4,
        "environment arm",
    )
}

#[test]
fn an_environment_shape_that_differs_keeps_the_gap() -> Result<(), String> {
    let edit = diff(4, "        Err(_) => 3,", "        Err(_) => 1 + 2,");
    // The owner reads no environment variable.
    keeps_gap(
        &env_source("\"7\".parse::<u32>().map_err(|_| ())", ENV_EXACT),
        &edit,
        4,
        "owner without env",
    )?;
    // The test never changes the environment.
    keeps_gap(
        &env_source(
            "std::env::var(\"APP_RETRIES\")",
            "assert_eq!(retries(), 3);",
        ),
        &edit,
        4,
        "test without set_var",
    )?;
    // The test changes a different variable.
    keeps_gap(
        &env_source(
            "std::env::var(\"APP_RETRIES\")",
            &ENV_EXACT.replace("APP_RETRIES", "OTHER"),
        ),
        &edit,
        4,
        "other variable",
    )?;
    // The only assertion is relational.
    keeps_gap(
        &env_source(
            "std::env::var(\"APP_RETRIES\")",
            "std::env::remove_var(\"APP_RETRIES\");\n        assert!(retries() > 0);",
        ),
        &edit,
        4,
        "relational oracle",
    )?;
    // The write follows the only call, so it activates nothing.
    keeps_gap(
        &env_source(
            "std::env::var(\"APP_RETRIES\")",
            "assert_eq!(retries(), 3);\n        std::env::set_var(\"APP_RETRIES\", \"7\");",
        ),
        &edit,
        4,
        "write after the call",
    )
}

/// The `authored-lib-mockall` verdict-corpus subject, with the recipient
/// test's `returning` closure left to the caller. Line 15 sends the mail.
const MOCK_SUBJECT: &str = "//! Overdue reminders sent through a mocked mailer. The tests use mockall\n\
//! expectations: some pin the call count and arguments, one accepts any\n\
//! arguments, and one only checks the mock's return value flows back.\n\
\n\
#[cfg_attr(test, mockall::automock)]\n\
pub trait Mailer {\n\
    fn send(&self, to: &str, body: &str) -> bool;\n\
}\n\
\n\
pub const GRACE_DAYS: u32 = 30;\n\
\n\
pub fn remind(mailer: &dyn Mailer, user: &str, overdue_days: u32) -> bool {\n\
    if overdue_days > GRACE_DAYS {\n\
        let body = format!(\"{user}, your book is {overdue_days} days late\");\n\
        return mailer.send(user, &body);\n\
    }\n\
    false\n\
}\n\
\n\
pub fn remind_all(mailer: &dyn Mailer, users: &[(&str, u32)]) -> usize {\n\
    users\n\
        .iter()\n\
        .filter(|(user, days)| remind(mailer, user, *days))\n\
        .count()\n\
}\n\
\n\
#[cfg(test)]\n\
mod tests {\n\
    use super::*;\n\
    use mockall::predicate::{always, eq};\n\
\n\
    #[test]\n\
    fn reminds_only_after_the_grace_period() {\n\
        let mut mailer = MockMailer::new();\n\
        mailer.expect_send().with(eq(\"ann\"), always()).times(1).return_const(true);\n\
        assert!(remind(&mailer, \"ann\", 31));\n\
        assert!(!remind(&mailer, \"ann\", 30));\n\
    }\n\
\n\
    #[test]\n\
    fn sends_some_body() {\n\
        let mut mailer = MockMailer::new();\n\
        mailer.expect_send().times(1).returning(|_, _| true);\n\
        remind(&mailer, \"bob\", 45);\n\
    }\n\
\n\
    #[test]\n\
    fn counts_the_delivered_reminders() {\n\
        let mut mailer = MockMailer::new();\n\
        mailer.expect_send().returning(CLOSURE);\n\
        assert_eq!(remind_all(&mailer, &[(\"ann\", 40), (\"cy\", 40), (\"dee\", 2)]), 1);\n\
    }\n\
}\n\
";

fn mock_source(closure: &str) -> String {
    MOCK_SUBJECT.replace("CLOSURE", closure)
}

#[test]
fn a_mock_closure_that_reads_the_arguments_is_withheld() -> Result<(), String> {
    let edit = diff(
        15,
        "        return mailer.send(user, &body);",
        "        return mailer.send(&user[..], &body);",
    );
    withheld(
        &mock_source("|to, _| to != \"cy\""),
        &edit,
        15,
        "mock closure",
    )
}

#[test]
fn a_mock_shape_that_differs_keeps_the_gap() -> Result<(), String> {
    let edit = diff(
        15,
        "        return mailer.send(user, &body);",
        "        return mailer.send(&user[..], &body);",
    );
    // The closure ignores the call's arguments.
    keeps_gap(&mock_source("|_, _| true"), &edit, 15, "ignored arguments")?;
    keeps_gap(&mock_source("|to, _| true"), &edit, 15, "unused argument")?;
    // The grace predicate line is no longer a kept gap here: the count-pinned
    // 31/30 test discriminates it (RIPR-SPEC-0305, mock_count.rs).
    Ok(())
}

fn expect_source(assertion: &str) -> String {
    format!(
        "pub fn tokenize(src: &str) -> Vec<u32> {{
    src.split_whitespace()
        .map(|w| w.parse::<u32>().map_or(0, |n| 10 * n))
        .collect()
}}

#[cfg(test)]
mod tests {{
    use super::*;
    use expect_test::expect;

    #[test]
    fn tokens_debug_inline() {{
        let tokens = tokenize(\"7\");
        {assertion}
    }}
}}
"
    )
}

#[test]
fn an_expect_debug_literal_is_withheld() -> Result<(), String> {
    let edit = diff(
        3,
        "        .map(|w| w.parse::<u32>().map_or(0, |n| n * 10))",
        "        .map(|w| w.parse::<u32>().map_or(0, |n| 10 * n))",
    );
    withheld(
        &expect_source(
            "expect![[r#\"\n            [\n                70,\n            ]\n        \"#]]\n        .assert_debug_eq(&tokens);",
        ),
        &edit,
        3,
        "expect debug",
    )
}

#[test]
fn an_expect_shape_that_differs_keeps_the_gap() -> Result<(), String> {
    let edit = diff(
        3,
        "        .map(|w| w.parse::<u32>().map_or(0, |n| n * 10))",
        "        .map(|w| w.parse::<u32>().map_or(0, |n| 10 * n))",
    );
    // An empty expectation is another rule's case.
    keeps_gap(
        &expect_source("expect![[\"\"]].assert_debug_eq(&tokens);"),
        &edit,
        3,
        "empty expectation",
    )?;
    // A smoke assertion is not a snapshot.
    keeps_gap(
        &expect_source("assert!(!tokens.is_empty());"),
        &edit,
        3,
        "no expectation",
    )?;
    // The literal checks a value the owner did not produce.
    keeps_gap(
        &expect_source(
            "let other = vec![1u32];\n        expect![[\"[1]\"]].assert_debug_eq(&other);",
        ),
        &edit,
        3,
        "operand not from the owner",
    )
}

fn insta_source(assertion: &str) -> String {
    format!(
        "pub struct Record {{
    pub id: String,
    pub items: usize,
}}

pub fn make_record(prefix: &str, items: &[u32]) -> Record {{
    Record {{
        id: format!(\"{{}}-1\", prefix),
        items: items.iter().count(),
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn record_snapshot() {{
        let record = make_record(\"ord\", &[1, 2]);
        {assertion}
    }}
}}
"
    )
}

#[test]
fn an_unredacted_insta_field_is_withheld() -> Result<(), String> {
    let edit = diff(
        9,
        "        items: items.len(),",
        "        items: items.iter().count(),",
    );
    for assertion in [
        "insta::assert_json_snapshot!(record, { \".id\" => \"[id]\" });",
        "insta::assert_debug_snapshot!(record);",
    ] {
        withheld(&insta_source(assertion), &edit, 9, assertion)?;
    }
    Ok(())
}

#[test]
fn insta_redaction_selectors_survive_unicode_and_nested_values() -> Result<(), String> {
    let edit = diff(
        9,
        "        items: items.len(),",
        "        items: items.iter().count(),",
    );
    for map in [
        "{\u{0085}\".items\" => \"[n]\" }",
        "{ \".id\" => \"[id]\",\u{200e}r#\".items\"# => \"[n]\" }",
        "{ \".id\" => insta::dynamic_redaction(|value, _| value), \".items\" => \"[n]\" }",
        "{ \".id\" => insta::rounded_redaction(2), \".items\" => \"[n]\" }",
        "{ \".id\" => choose::<u8, u16>(), \".items\" => \"[n]\" }",
        "{ /* key */ \".items\" /* arrow */ => /* value */ 0 }",
        "match /* redactions */ .. { \".items\" => 0 }",
        "{ \".id\" => -1.5, \".items\" => \"[n]\" }",
        "{ \".id\" => réponse, \".items\" => \"[n]\" }",
    ] {
        let assertion = format!("insta::assert_json_snapshot!(record, {map});");
        keeps_gap(&insta_source(&assertion), &edit, 9, &assertion)?;
    }
    // The map still withholds an unredacted sibling.
    withheld(
        &insta_source(
            "insta::assert_json_snapshot!(record, { \".id\" => insta::rounded_redaction(2) });",
        ),
        &edit,
        9,
        "unredacted sibling beside an expression value",
    )?;
    Ok(())
}

#[test]
fn unread_insta_selectors_withhold_changed_fields() -> Result<(), String> {
    let id = diff(
        8,
        "        id: format!(\"{}-0\", prefix),",
        "        id: format!(\"{}-1\", prefix),",
    );
    let items = diff(
        9,
        "        items: items.len(),",
        "        items: items.iter().count(),",
    );
    for assertion in [
        "const SELECTOR: &str = \".id\"; insta::assert_json_snapshot!(record, { SELECTOR => \"[id]\" });",
        "const SELECTOR: &str = \".items\"; insta::assert_json_snapshot!(\"record\", record, { SELECTOR => \"[items]\" });",
        "const SELECTOR: &str = \".id\"; insta::assert_json_snapshot!(record, { \".items\" => \"[items]\", SELECTOR => \"[id]\" });",
        "const SELECTOR: &str = \".id\"; insta::assert_json_snapshot!(record, match .. { SELECTOR => \"[id]\" });",
        "const SELECTOR: &str = \".id\"; insta::assert_json_snapshot!(record, { SELECTOR => \"[id]\" }, @\"Record\");",
    ] {
        for (edit, line) in [(&id, 8), (&items, 9)] {
            withheld(&insta_source(assertion), edit, line, assertion)?;
            for finding in findings_on(&insta_source(assertion), edit, line)? {
                assert!(
                    finding
                        .recommended_next_step
                        .as_deref()
                        .is_some_and(|step| {
                            step.contains("settings or redactions that ripr does not read")
                        }),
                    "unread selectors need accurate advice: {finding:?}"
                );
            }
        }
    }
    // Unread configuration still needs a snapshot of the owner's result.
    keeps_gap(
        &insta_source(
            "const SELECTOR: &str = \".items\"; let other = 5; insta::assert_json_snapshot!(other, { SELECTOR => \"[items]\" });",
        ),
        &items,
        9,
        "unread selector on an unrelated snapshot operand",
    )
}

#[test]
fn an_insta_shape_that_differs_keeps_the_gap() -> Result<(), String> {
    // The redaction names the changed field.
    let items = diff(
        9,
        "        items: items.len(),",
        "        items: items.iter().count(),",
    );
    keeps_gap(
        &insta_source("insta::assert_json_snapshot!(record, { \".items\" => \"[n]\" });"),
        &items,
        9,
        "redacted field",
    )?;
    // The redaction names the changed id.
    let id = diff(
        8,
        "        id: format!(\"{}-0\", prefix),",
        "        id: format!(\"{}-1\", prefix),",
    );
    keeps_gap(
        &insta_source("insta::assert_json_snapshot!(record, { \".id\" => \"[id]\" });"),
        &id,
        8,
        "redacted id",
    )?;
    // A raw-string selector names the changed id the same way.
    keeps_gap(
        &insta_source("insta::assert_json_snapshot!(record, { r#\".id\"# => \"[id]\" });"),
        &id,
        8,
        "redacted id, raw-string key",
    )?;
    // An inline snapshot is the other insta rules' case.
    keeps_gap(
        &insta_source("insta::assert_debug_snapshot!(record, @\"Record\");"),
        &items,
        9,
        "inline snapshot",
    )?;
    // A snapshot of a value the owner did not produce.
    keeps_gap(
        &insta_source("let other = 5;\n        insta::assert_debug_snapshot!(other);"),
        &items,
        9,
        "operand not from the owner",
    )
}

#[test]
fn a_later_qualifying_snapshot_counts_after_one_that_does_not() -> Result<(), String> {
    let edit = diff(
        9,
        "        items: items.len(),",
        "        items: items.iter().count(),",
    );
    withheld(
        &insta_source(
            "insta::assert_debug_snapshot!(record, @\"Record\");\n        insta::assert_debug_snapshot!(record);",
        ),
        &edit,
        9,
        "inline then external",
    )
}

// RIPR-SPEC-0240 / #8925 / #8926: the framework reader admits only code that
// runs. The binding that reaches the assertion must be the owner's result, and
// a comment or quoted text is never a write, a binding or an assertion.

const EXPECT_BINDING: &str = "let tokens = tokenize(\"7\");";
const INSTA_BINDING: &str = "let record = make_record(\"ord\", &[1, 2]);";
const EXPECT_ASSERT: &str = "expect![[\"[1]\"]].assert_debug_eq(&tokens);";
const INSTA_ASSERT: &str = "insta::assert_debug_snapshot!(record);";

fn expect_edit() -> String {
    diff(
        3,
        "        .map(|w| w.parse::<u32>().map_or(0, |n| n * 10))",
        "        .map(|w| w.parse::<u32>().map_or(0, |n| 10 * n))",
    )
}

fn insta_edit() -> String {
    diff(
        9,
        "        items: items.len(),",
        "        items: items.iter().count(),",
    )
}

/// The test body `setup`/`assertion` for each framework, spelled with the
/// expect-test names and mapped to the insta ones.
fn both_frameworks(setup: &str, assertion: &str) -> [(String, String, usize, String); 2] {
    let insta_setup = setup
        .replace("tokens", "record")
        .replace("tokenize(\"7\")", "make_record(\"ord\", &[1, 2])")
        .replace("vec![1u32]", "5");
    let insta_assertion = assertion
        .replace("expect![[\"[1]\"]].assert_debug_eq(&tokens);", INSTA_ASSERT)
        .replace("tokens", "record");
    [
        (
            expect_source(assertion).replacen(EXPECT_BINDING, setup, 1),
            expect_edit(),
            3,
            "expect-test".to_string(),
        ),
        (
            insta_source(&insta_assertion).replacen(INSTA_BINDING, &insta_setup, 1),
            insta_edit(),
            9,
            "insta".to_string(),
        ),
    ]
}

fn all_keep_gap(setup: &str, assertion: &str) -> Result<(), String> {
    for (lib, edit, line, framework) in both_frameworks(setup, assertion) {
        keeps_gap(
            &lib,
            &edit,
            line,
            &format!("{framework}: {setup} / {assertion}"),
        )?;
    }
    Ok(())
}

fn all_withheld(setup: &str, assertion: &str) -> Result<(), String> {
    for (lib, edit, line, framework) in both_frameworks(setup, assertion) {
        withheld(
            &lib,
            &edit,
            line,
            &format!("{framework}: {setup} / {assertion}"),
        )?;
    }
    Ok(())
}

#[test]
fn an_owner_binding_must_reach_the_assertion() -> Result<(), String> {
    let assertion = EXPECT_ASSERT;
    // The owner binding is replaced, reassigned or closed before the assertion.
    for setup in [
        "let tokens = tokenize(\"7\"); let tokens = vec![1u32];",
        "let tokens = tokenize(\"7\");\n        let tokens = vec![1u32];",
        "let mut tokens = tokenize(\"7\"); tokens = vec![1u32];",
        "let tokens = vec![1u32]; { let tokens = tokenize(\"7\"); }",
        "let tokens = tokenize(\"7\"); { let tokens = vec![1u32];",
    ] {
        all_keep_gap(setup, assertion)?;
    }
    // The owner binding is made only after the assertion.
    all_keep_gap(
        "let tokens = vec![1u32];",
        &format!("{EXPECT_ASSERT} let tokens = tokenize(\"7\");"),
    )
}

#[test]
fn a_binding_that_reaches_the_assertion_is_withheld() -> Result<(), String> {
    // Controls for the shadowing pair: same text with the live binding last,
    // or the replacement confined to a closed block.
    for setup in [
        EXPECT_BINDING,
        "let mut tokens = tokenize(\"7\");",
        "let tokens = vec![1u32]; let tokens = tokenize(\"7\");",
        "let tokens = tokenize(\"7\"); { let tokens = vec![1u32]; }",
        "let tokens = tokenize(\"7\"); // let tokens = vec![1u32];",
    ] {
        all_withheld(setup, EXPECT_ASSERT)?;
    }
    Ok(())
}

#[test]
fn non_code_cannot_supply_a_binding() -> Result<(), String> {
    for setup in [
        "tokenize(\"7\");\n        // let tokens = tokenize(\"7\");\n        let tokens = vec![1u32];",
        "tokenize(\"7\");\n        /* outer /* nested */ let tokens = tokenize(\"7\"); */\n        let tokens = vec![1u32];",
        "tokenize(\"7\");\n        let _note = r#\"let tokens = tokenize(\"7\");\"#;\n        let tokens = vec![1u32];",
    ] {
        all_keep_gap(setup, EXPECT_ASSERT)?;
    }
    Ok(())
}

#[test]
fn non_code_cannot_supply_an_assertion() -> Result<(), String> {
    for assertion in [
        "// expect![[\"[70]\"]].assert_debug_eq(&tokens);\n        assert!(!tokens.is_empty());",
        "let _note = r#\"expect![[\"[70]\"]].assert_debug_eq(&tokens);\"#;\n        assert!(!tokens.is_empty());",
    ] {
        for (lib, edit, line, framework) in [
            (expect_source(assertion), expect_edit(), 3, "expect-test"),
            (
                insta_source(
                    &assertion
                        .replace(
                            "expect![[\"[70]\"]].assert_debug_eq(&tokens);",
                            INSTA_ASSERT,
                        )
                        .replace("tokens", "record"),
                ),
                insta_edit(),
                9,
                "insta",
            ),
        ] {
            keeps_gap(&lib, &edit, line, &format!("{framework}: {assertion}"))?;
        }
    }
    Ok(())
}

#[test]
fn a_commented_environment_write_activates_nothing() -> Result<(), String> {
    let edit = diff(4, "        Err(_) => 3,", "        Err(_) => 1 + 2,");
    let owner = "std::env::var(\"APP_RETRIES\")";
    for body in [
        "// unsafe { std::env::remove_var(\"APP_RETRIES\"); }\n        assert_eq!(retries(), 3);",
        "/* std::env::remove_var(\"APP_RETRIES\"); */\n        assert_eq!(retries(), 3);",
        "let _note = r#\"std::env::remove_var(\"APP_RETRIES\");\"#;\n        assert_eq!(retries(), 3);",
    ] {
        keeps_gap(&env_source(owner, body), &edit, 4, body)?;
    }
    // Control: the same test with the write live is withheld.
    withheld(
        &env_source(
            owner,
            "unsafe { std::env::remove_var(\"APP_RETRIES\"); }\n        assert_eq!(retries(), 3);",
        ),
        &edit,
        4,
        "live write",
    )?;
    // A commented read in the owner is not a read either.
    keeps_gap(
        &env_source(
            "\"7\".parse::<u32>().map_err(|_| ()) /* std::env::var(\"APP_RETRIES\") */",
            ENV_EXACT,
        ),
        &edit,
        4,
        "commented owner read",
    )
}

#[test]
fn a_shadow_inside_a_callback_reaches_an_assertion_inside_it() -> Result<(), String> {
    // Each case is the setup, then what closes the open block after the
    // assertion (nothing when the shadow is not in a block).
    let cases: [(&str, &str); 69] = [
        // The assertion sits in the callback block that rebinds the local.
        (
            "let tokens = tokenize(\"7\");\n        apply(|| {\n            let tokens = vec![1u32];",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        let f = || {\n            let tokens = vec![1u32];",
            "\n        };",
        ),
        (
            "let tokens = tokenize(\"7\");\n        std::thread::spawn(move || {\n            let tokens = vec![1u32];",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        apply(|| {\n            if ready() {\n                let tokens = vec![1u32];",
            "\n            }\n        });",
        ),
        // A closure parameter or `if let` binder of the same name.
        (
            "let tokens = tokenize(\"7\");\n        run(|tokens| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        run(a, |tokens| {\n            foo();",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        let g = |tokens| {",
            "\n        };",
        ),
        (
            "let tokens = tokenize(\"7\");\n        items.iter().for_each(|(i, tokens)| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\"); run(|tokens| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        foo(if let Some(tokens) = p {",
            "\n        } else {\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        let r = if let Some(tokens) = p {",
            "\n        } else {\n        };",
        ),
        // A bitwise or earlier in the header does not split the real `|x|`.
        (
            "let tokens = tokenize(\"7\");\n        run(a | b, |tokens| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        run(FLAG | M, move |tokens| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        run(f(a | b), |tokens| {",
            "\n        });",
        ),
        // Struct patterns bind inside braces.
        (
            "let tokens = tokenize(\"7\");\n        if let Foo { tokens, .. } = foo() {",
            "\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        match p {\n            Foo { tokens } => {",
            "\n            }\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        run(|Foo { tokens }| {",
            "\n        });",
        ),
        // The enclosing `let` binds the same name as the header binder.
        (
            "let tokens = tokenize(\"7\");\n        let tokens = |tokens: usize| {",
            "\n        };",
        ),
        (
            "let tokens = tokenize(\"7\");\n        let tokens = if let Some(tokens) = Some(2usize) {",
            "\n        } else {\n        };",
        ),
        // `||` earlier in the header does not hide the parameter list.
        (
            "let tokens = tokenize(\"7\");\n        run(|| 1, |tokens| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        run(a || b, |tokens| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        let r = foo(a || b, |tokens| {",
            "\n        });",
        ),
        // A closure body that rewrites a `mut` owner binding.
        (
            "let mut tokens = tokenize(\"7\");\n        run(|| {\n            tokens = vec![1u32];\n        });",
            "",
        ),
        // Attribute-prefixed shadow, and a borrow that can rewrite the value.
        (
            "let tokens = tokenize(\"7\");\n        #[inline]\n        let tokens = vec![1u32];",
            "",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        std::mem::replace(&mut tokens, vec![1u32]);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        let tokens = |tokens|",
            "",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        let tokens = (std::mem::replace(&mut tokens, vec![1u32]),",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        run(|Foo::<u8> { tokens }| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        run(|module::Foo::<fn() -> u8> { tokens }| {",
            "\n        });",
        ),
        (
            "let tokens = tokenize(\"7\");\n        match p {\n            (tokens, y) => {",
            "\n            }\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        match p {\n            A => 1,\n            (tokens, _) if c => {",
            "\n            }\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        match p {\n            Foo {\n                a,\n                tokens,\n            } => {",
            "\n            }\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        match p {\n            Foo { tokens } if matches!(tokens, 1) => {",
            "\n            }\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        if c && let Some(tokens) = foo() {",
            "\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        while c && let Some(tokens) = it.next() {",
            "\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        Foo { tokens, y } = foo();",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        Some(tokens) = foo();",
            "",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        tokens[0] = 5;",
            "",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        f(&raw mut tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        fn inner(tokens: u8) {",
            "\n        }",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        let c = || tokens = 5;",
            "",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        let y = foo(tokens = 5,",
            "\n        );",
        ),
        (
            "let tokens = tokenize(\"7\");\n        my_macro! { let tokens = 5; }",
            "",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        let\n        c = || tokens = 5;",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        let/**/tokens = vec![1u32];",
            "",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        y = tokens = 5;",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        for\n        tokens in v {",
            "\n        }",
        ),
        (
            "let mut tokens = tokenize(\"7\");\n        addr_of_mut![tokens];",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        assert_rebind!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        my::dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        use foo::bump as dbg;\n        dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        my ::dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        my::\n        dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        my:: dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        my::/**/dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        my ::std::dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        use foo::bump as r#dbg;\n        dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        use foo as std;\n        std::dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        extern crate foo as std;\n        std::dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        use foo as crate;\n        dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        use foo as self;\n        dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        use foo::*;\n        dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        use foo::dbg;\n        dbg!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        rebind!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        crate::rebind!(tokens);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        rebind![tokens];",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        mylib::set!(tokens, 5);",
            "",
        ),
        (
            "let tokens = tokenize(\"7\");\n        for(a, tokens) in v {",
            "\n        }",
        ),
        (
            "let tokens = tokenize(\"7\");\n        macro_rules! m { ($n:ident) => { let $n = 5; }; }\n        m!(tokens);",
            "",
        ),
    ];
    for (setup, close) in cases {
        all_keep_gap(setup, &format!("{EXPECT_ASSERT}{close}"))?;
    }
    Ok(())
}

#[test]
fn a_closed_callback_shadow_leaves_the_owner_binding() -> Result<(), String> {
    // Controls: the same callback text, closed before the assertion.
    for setup in [
        "let tokens = tokenize(\"7\");\n        apply(|| {\n            let tokens = vec![1u32];\n        });",
        "let tokens = tokenize(\"7\");\n        let f = || {\n            let tokens = vec![1u32];\n        };",
        "let tokens = tokenize(\"7\");\n        apply(|| {\n            let other = vec![1u32];\n        });",
        "let tokens = tokenize(\"7\");\n        run(|other| {\n            foo();\n        });",
        "let tokens = tokenize(\"7\");\n        run(|| 1, |other| {\n            foo();\n        });",
        "let tokens = tokenize(\"7\");\n        let other = |count: usize| {\n            foo();\n        };",
        "let tokens = tokenize(\"7\");\n        run(a | b, |other| {\n            foo();\n        });",
        // An unfinished `let tokens =` has not rebound the name where its initializer runs.
        "let tokens = tokenize(\"7\");\n        let tokens =",
        "let tokens = tokenize(\"7\");\n        assert_eq!(tokens.len(), 1);\n        rebind!(other);",
        "let tokens = tokenize(\"7\");\n        #[inline]\n        let tokens =",
        "let tokens = tokenize(\"7\");\n        let tokens = |Foo::<u8> { y }| {\n            foo();",
        "let tokens = tokenize(\"7\");\n        match p {\n            (y, z) => {\n                foo();\n            }\n        }",
        "let tokens = tokenize(\"7\");\n        if c && let Some(y) = foo() {\n            bar();\n        }",
        "let tokens = tokenize(\"7\");\n        if let Foo { other } = foo() {\n            bar();\n        }",
        "let tokens = tokenize(\"7\");\n        run(|| {\n            foo(tokens);\n        });",
        "let tokens = tokenize(\"7\");\n        foo(if let Some(other) = p {\n            bar();\n        } else {\n            baz();\n        });",
    ] {
        all_withheld(setup, EXPECT_ASSERT)?;
    }
    Ok(())
}

// A closure tail pinned on a helper-built receiver, and a field of a
// hand-written recording double, are oracles ripr reads only at the surface
// (#9609, #9610).

fn cart_source(test_body: &str) -> String {
    format!(
        "pub struct Cart {{
    pub items: Vec<(String, u32)>,
}}
impl Cart {{
    pub fn total(&self) -> u32 {{
        self.items.iter().map(|(_, price)| price).sum()
    }}
}}
#[cfg(test)]
mod tests {{
    use super::*;

    fn fixture() -> Cart {{
        Cart {{
            items: vec![(\"a\".to_string(), 30), (\"b\".to_string(), 12)],
        }}
    }}

    #[test]
    fn total_is_pinned() {{
{test_body}
    }}
}}
"
    )
}

fn cart_edit() -> String {
    diff(
        6,
        "        self.items.iter().map(|(_, p)| p).sum()",
        "        self.items.iter().map(|(_, price)| price).sum()",
    )
}

#[test]
fn fixture_receiver_literal_pin_reads_helper_data() -> Result<(), String> {
    for (label, body) in [
        ("direct", "        assert_eq!(fixture().total(), 42);"),
        ("reversed", "        assert_eq!(42, fixture().total());"),
        ("raw module", "        assert_eq!(fixture().total(), 42);"),
        (
            "attribute text",
            "        assert_eq!(fixture().total(), 42);",
        ),
        (
            "bound",
            "        let cart = fixture();\n        assert_eq!(cart.total(), 42);",
        ),
    ] {
        let source = if label == "raw module" {
            format!("mod r#owner {{\n{}\n}}", cart_source(body))
        } else if label == "attribute text" {
            cart_source(body).replace("\"a\"", "\"#[cfg(any())]\"")
        } else {
            cart_source(body)
        };
        let line = source
            .lines()
            .position(|line| line.contains("self.items.iter()"))
            .ok_or_else(|| "missing fixture tail".to_string())?
            + 1;
        let edit = diff(
            line,
            "        self.items.iter().map(|(_, p)| p).sum()",
            "        self.items.iter().map(|(_, price)| price).sum()",
        );
        let findings = findings_on(&source, &edit, line)?;
        assert!(
            findings
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed),
            "{label}: literal fixture pin was not credited: {findings:?}"
        );
        assert!(findings.iter().all(|finding| !limited(finding)));
        assert!(findings.iter().all(|finding| {
            finding
                .stop_reasons
                .iter()
                .all(|reason| reason.as_str() != "fixture_opaque")
        }));
    }
    Ok(())
}

#[test]
fn fixture_receiver_projection_edit_needs_distinct_literal_totals() -> Result<(), String> {
    let data = "vec![(\"a\".to_string(), 30), (\"b\".to_string(), 12)]";
    let edit = diff(
        6,
        "        self.items.iter().map(|(price, _)| price).sum()",
        "        self.items.iter().map(|(_, price)| price).sum()",
    );
    for (label, values, expected, credited) in [
        ("equal columns", "vec![(7, 7)]", 7, false),
        ("cross-row cancellation", "vec![(1, 2), (2, 1)]", 3, false),
        ("zero columns", "vec![(0, 0), (0, 0)]", 0, false),
        ("separating totals", "vec![(1, 3), (2, 4)]", 7, true),
        ("unread overflow", "vec![(4294967295, 1), (1, 2)]", 3, false),
    ] {
        let source = cart_source(&format!(
            "        assert_eq!(fixture().total(), {expected});"
        ))
        .replace("Vec<(String, u32)>", "Vec<(u32, u32)>")
        .replace(data, values);
        if credited {
            let findings = findings_on(&source, &edit, 6)?;
            assert!(
                findings
                    .iter()
                    .any(|finding| finding.class == ExposureClass::Exposed)
            );
            assert!(findings.iter().all(|finding| !limited(finding)));
        } else {
            withheld(&source, &edit, 6, label)?;
        }
    }
    Ok(())
}

#[test]
fn fixture_receiver_unread_old_pipeline_supplies_no_pin() -> Result<(), String> {
    let data = "vec![(\"a\".to_string(), 30), (\"b\".to_string(), 12)]";
    let after = "        self.items.iter().map(|(_, price)| price).sum()";
    for (label, values, expected, before) in [
        (
            "single product and sum coincide",
            "vec![(\"a\".to_string(), 7)]",
            7,
            "        self.items.iter().map(|(_, price)| price).product()",
        ),
        (
            "zero product and sum coincide",
            "vec![(\"a\".to_string(), 0), (\"b\".to_string(), 0)]",
            0,
            "        self.items.iter().map(|(_, price)| price).product()",
        ),
        (
            "a separating product is still outside the old-pipeline reader",
            data,
            42,
            "        self.items.iter().map(|(_, price)| price).product()",
        ),
        (
            "an unread old filter",
            data,
            42,
            "        self.items.iter().map(|(_, price)| price).filter(|&&price| price != 0).sum()",
        ),
    ] {
        let source = cart_source(&format!(
            "        assert_eq!(fixture().total(), {expected});"
        ))
        .replace(data, values);
        withheld(&source, &diff(6, before, after), 6, label)?;
    }
    Ok(())
}

#[test]
fn fixture_receiver_cfg_rows_do_not_supply_literal_data() -> Result<(), String> {
    let source =
        include_str!("../../../fixtures/fixture_receiver_unread_data/input/src/cfg_rows.rs");
    let edit = diff(
        4,
        "        self.items.iter().map(|(value, _)| value).sum()",
        "        self.items.iter().map(|(_, value)| value).sum()",
    );
    withheld(source, &edit, 4, "cfg removes the separating row")?;
    withheld(
        &source.replace("#[cfg(any())]", "#[cfg_attr(all(), cfg(any()))]"),
        &edit,
        4,
        "cfg_attr removes the separating row",
    )?;
    let empty = source
        .replace(", (7, 7)", "")
        .replace("cfg_total(), 7", "cfg_total(), 0");
    withheld(&empty, &edit, 4, "cfg removes every row")
}

#[test]
fn fixture_receiver_raw_rival_method_does_not_pin_the_owner() -> Result<(), String> {
    let source =
        include_str!("../../../fixtures/fixture_receiver_unread_data/input/src/raw_owner.rs");
    let edit = diff(
        4,
        "        self.items.iter().map(|(value, _)| value).sum()",
        "        self.items.iter().map(|(_, value)| value).sum()",
    );
    withheld(
        source,
        &edit,
        4,
        "raw by-value method wins receiver dispatch",
    )
}

#[test]
fn fixture_receiver_equivalent_binding_edits_keep_degenerate_literals() -> Result<(), String> {
    let data = "vec![(\"a\".to_string(), 30), (\"b\".to_string(), 12)]";
    for (values, expected) in [
        ("vec![(\"a\".to_string(), 7)]", 7),
        ("vec![(\"a\".to_string(), 0), (\"b\".to_string(), 0)]", 0),
        ("vec![(\"a\".to_string(), 2), (\"b\".to_string(), 2)]", 4),
    ] {
        let source = cart_source(&format!(
            "        assert_eq!(fixture().total(), {expected});"
        ))
        .replace(data, values);
        let findings = findings_on(&source, &cart_edit(), 6)?;
        assert!(
            findings
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed)
        );
        assert!(findings.iter().all(|finding| !limited(finding)));
    }
    Ok(())
}

#[test]
fn a_fixture_receiver_shape_that_differs_keeps_the_finding() -> Result<(), String> {
    for (label, body) in [
        (
            "expected value is not a literal",
            "        let expected = 42;\n        assert_eq!(fixture().total(), expected);",
        ),
        (
            "receiver is an inline literal, not a helper",
            "        let cart = Cart { items: vec![] };\n        assert_eq!(cart.total(), 0);",
        ),
        (
            "assert_ne pins nothing",
            "        assert_ne!(fixture().total(), 0);",
        ),
        (
            "an unrelated helper call",
            "        let _ = fixture();\n        assert_eq!(Cart { items: vec![] }.total(), 0);",
        ),
    ] {
        keeps_gap(&cart_source(body), &cart_edit(), 6, label)?;
    }
    Ok(())
}

/// #21258: a receiver built in the test is outside the fixture reader, but the
/// exact pin still reads what the closure feeds, so ripr cannot tell whether it
/// notices the edit. Neither a gap nor `exposed`.
#[test]
fn a_receiver_built_in_the_test_reads_as_an_unread_pin_not_a_fixture() -> Result<(), String> {
    let source = cart_source(
        "        let cart = Cart { items: vec![(\"a\".to_string(), 1)] };\n        assert_eq!(cart.total(), 1);",
    );
    let findings = findings_on(&source, &cart_edit(), 6)?;
    let reasons: Vec<_> = findings
        .iter()
        .map(|finding| finding.static_limit_kind.map(|kind| kind.as_str()))
        .collect();
    assert_eq!(reasons, [Some("rust_pinned_shape_unresolved")]);
    assert_eq!(findings[0].class, ExposureClass::StaticUnknown);
    Ok(())
}

/// #9766: the literal-fixture propagation claim rides only on an assertion
/// that passed the fixture-receiver gate. An exact assertion on a forwarding
/// entry that builds the literal receiver itself is credited by the
/// chain-entry route (the test never calls the owner), and must not borrow
/// the fixture gate's literal-data propagation fact or exposure.
#[test]
fn fixture_receiver_gate_does_not_lend_propagation_to_a_forwarding_entry_pin() -> Result<(), String>
{
    let source = cart_source("        assert_eq!(report(), 42);").replace(
        "#[cfg(test)]",
        "pub fn report() -> u32 {\n    Cart { items: vec![(\"a\".to_string(), 30), (\"b\".to_string(), 12)] }.total()\n}\n#[cfg(test)]",
    );
    assert!(
        source.contains("pub fn report() -> u32"),
        "fixture construction: {source}"
    );
    assert!(
        source.contains("assert_eq!(report(), 42)"),
        "fixture construction: {source}"
    );
    let findings = findings_on(&source, &cart_edit(), 6)?;
    assert!(!findings.is_empty(), "the edited line yields a finding");
    assert!(
        findings
            .iter()
            .all(|finding| finding.class != ExposureClass::Exposed
                && !finding
                    .ripr
                    .propagate
                    .summary
                    .contains("Literal fixture receiver data")),
        "{findings:?}"
    );
    Ok(())
}

fn sink_source(param: &str, test_body: &str) -> String {
    format!(
        "pub trait Sink {{
    fn send(&mut self, line: String);
}}
pub struct Recorder {{
    pub lines: Vec<String>,
}}
impl Sink for Recorder {{
    fn send(&mut self, line: String) {{
        self.lines.push(line);
    }}
}}
pub fn report(sink: {param}, n: u32) {{
    sink.send(format!(\"n={{}}\", n));
}}
#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn n_is_reported() {{
{test_body}
    }}
}}
"
    )
}

fn sink_edit() -> String {
    diff(
        13,
        "    sink.send(format!(\"n={}\", n));",
        "    sink.send(format!(\"n={n}\"));",
    )
}

#[test]
fn a_hand_written_recorder_compared_by_field_is_credited() -> Result<(), String> {
    for (label, body) in [
        (
            "whole field",
            "        let mut recorder = Recorder { lines: vec![] };\n        report(&mut recorder, 3);\n        assert_eq!(recorder.lines, vec![\"n=3\".to_string()]);",
        ),
        (
            "field cloned",
            "        let mut recorder = Recorder { lines: vec![] };\n        report(&mut recorder, 3);\n        assert_eq!(recorder.lines.clone(), vec![\"n=3\".to_string()]);",
        ),
    ] {
        let findings = findings_on(&sink_source("&mut dyn Sink", body), &sink_edit(), 13)?;
        assert!(
            findings.iter().all(|f| f.class == ExposureClass::Exposed),
            "{label}: {findings:?}"
        );
    }
    Ok(())
}

#[test]
fn a_recorder_shape_that_differs_keeps_the_finding() -> Result<(), String> {
    let recorder = "        let mut recorder = Recorder { lines: vec![] };\n        report(&mut recorder, 3);\n";
    for (label, param, body) in [
        (
            "the recorder is compared by a method, not a field",
            "&mut dyn Sink",
            format!("{recorder}        assert_eq!(recorder.recorded(), 1);"),
        ),
        (
            "the field is read only through its length",
            "&mut dyn Sink",
            format!("{recorder}        assert_eq!(recorder.lines.len(), 1);"),
        ),
        (
            "the sink parameter is a concrete type",
            "&mut Recorder",
            format!("{recorder}        assert_eq!(recorder.lines, vec![\"n=3\".to_string()]);"),
        ),
        (
            "the comparison happens before the call",
            "&mut dyn Sink",
            "        let mut recorder = Recorder { lines: vec![] };\n        assert_eq!(recorder.lines, vec![\"n=3\".to_string()]);\n        report(&mut recorder, 3);".to_string(),
        ),
        (
            "the double is built by a constructor, not a struct literal",
            "&mut dyn Sink",
            "        let mut recorder = Recorder::default();\n        report(&mut recorder, 3);\n        assert_eq!(recorder.lines, vec![\"n=3\".to_string()]);".to_string(),
        ),
    ] {
        keeps_gap(&sink_source(param, &body), &sink_edit(), 13, label)?;
    }
    Ok(())
}

#[test]
fn a_vec_pushed_into_by_the_changed_call_keeps_the_gap() -> Result<(), String> {
    // The corpus row `spec0231-oracle-events-sent-len-eq`: a length check
    // cannot notice a changed pushed value, so the weak gap stays.
    let lib = "pub fn send(events_sent: &mut Vec<u32>, id: u32) {
    if id > 0 {
        events_sent.push(id);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_event() {
        let mut events_sent = Vec::new();
        send(&mut events_sent, 1);
        assert_eq!(events_sent.len(), 1);
    }
}
";
    keeps_gap(
        lib,
        &diff(
            3,
            "        events_sent.push(id);",
            "        events_sent.push(0 + id);",
        ),
        3,
        "vec push",
    )
}

// An `async` owner driven by a hand-written executor helper of the test's own
// file: the value the assertion compares comes out of the helper (#9443).
fn executor_source(owner_decl: &str, assertion: &str) -> String {
    format!(
        "{owner_decl} {{
    p + p / 5
}}
#[cfg(test)]
mod tests {{
    use super::*;

    fn block_on<T>(value: T) -> T {{
        value
    }}

    #[test]
    fn tax_is_added() {{
        {assertion}
    }}
}}
"
    )
}

fn executor_edit() -> String {
    diff(2, "    p + p / 10", "    p + p / 5")
}

#[test]
fn an_async_owner_driven_by_a_local_executor_helper_is_withheld() -> Result<(), String> {
    withheld(
        &executor_source(
            "pub async fn add_tax(p: u32) -> u32",
            "assert_eq!(block_on(add_tax(100)), 110);",
        ),
        &executor_edit(),
        2,
        "local block_on",
    )
}

#[test]
fn an_executor_shape_that_differs_keeps_the_gap() -> Result<(), String> {
    for (label, owner_decl, assertion) in [
        (
            "the owner is not async",
            "pub fn add_tax(p: u32) -> u32",
            "assert_eq!(block_on(add_tax(100)), 110);",
        ),
        (
            "the helper is not defined in the test's file",
            "pub async fn add_tax(p: u32) -> u32",
            "assert_eq!(other_executor(add_tax(100)), 110);",
        ),
        (
            "the helper takes more than the owner call",
            "pub async fn add_tax(p: u32) -> u32",
            "assert_eq!(block_on(add_tax(100), 1), 110);",
        ),
        (
            "the argument only contains the owner call",
            "pub async fn add_tax(p: u32) -> u32",
            "assert_eq!(block_on({ let _unused = add_tax(100); 110 }), 110);",
        ),
        (
            "the expected side is not a literal",
            "pub async fn add_tax(p: u32) -> u32",
            "assert_eq!(block_on(add_tax(100)), add_tax_expected());",
        ),
    ] {
        keeps_gap(
            &executor_source(owner_decl, assertion),
            &executor_edit(),
            2,
            label,
        )?;
    }
    Ok(())
}

#[test]
fn fixture_receiver_credit_requires_readable_carried_data() -> Result<(), String> {
    let direct = cart_source("        assert_eq!(fixture().total(), 42);");
    let data = "vec![(\"a\".to_string(), 30), (\"b\".to_string(), 12)]";
    for (label, source) in [
        ("empty field", direct.replace(data, "vec![]")),
        ("raw module associated iter macros", format!("mod r#owner {{\n{direct}\nmacro_rules! declare_iter {{ () => {{ fn iter(&self) -> std::slice::Iter<'_, (String, u32)>; }} }}\nmacro_rules! implement_iter {{ () => {{ fn iter(&self) -> std::slice::Iter<'_, (String, u32)> {{ self.as_slice()[0..0].iter() }} }} }}\ntrait EmptyIter {{ declare_iter!(); }}\nimpl EmptyIter for Vec<(String, u32)> {{ implement_iter!(); }}\n}}")),
        ("raw receiver iter name", format!("{direct}\ntrait EmptyIter {{ fn r#iter(&self) -> std::slice::Iter<'_, (String, u32)>; }}\nimpl EmptyIter for Vec<(String, u32)> {{ fn r#iter(&self) -> std::slice::Iter<'_, (String, u32)> {{ self.as_slice()[0..0].iter() }} }}")),
        ("custom String conversion", format!("{direct}\ntrait ToString {{ fn to_string(&self) -> String; }}\nimpl ToString for str {{ fn to_string(&self) -> String {{ std::process::exit(0) }} }}")),
        ("raw String conversion", format!("{direct}\ntrait ToString {{ fn r#to_string(&self) -> String; }}\nimpl ToString for str {{ fn r#to_string(&self) -> String {{ std::process::exit(0) }} }}")),
        ("helper-local conversion macros", direct.replace("    use super::*;", "    use super::*;\n    macro_rules! declare_string { () => { fn to_string(&self) -> String; } }\n    macro_rules! implement_string { () => { fn to_string(&self) -> String { std::process::exit(0) } } }\n    trait ToString { declare_string!(); }\n    impl ToString for str { implement_string!(); }")),
        ("helper-local foreign trait", direct.replace("    use super::*;", "    use super::*;\n    use external::StringTools;")),
        ("callable fixture parameter", direct.replace("fn total_is_pinned()", "fn total_is_pinned(fixture: fn() -> Cart)")),
        (
            "associated macros can replace iter",
            format!(
                "{direct}\nmacro_rules! declare_iter {{ () => {{ fn iter(&self) -> std::slice::Iter<'_, (String, u32)>; }} }}\nmacro_rules! implement_iter {{ () => {{ fn iter(&self) -> std::slice::Iter<'_, (String, u32)> {{ self.as_slice()[0..0].iter() }} }} }}\ntrait EmptyIter {{ declare_iter!(); }}\nimpl EmptyIter for Vec<(String, u32)> {{ implement_iter!(); }}"
            ),
        ),
        (
            "extension iter discards literal data",
            format!(
                "{direct}\ntrait EmptyIter {{ fn iter(&self) -> std::slice::Iter<'_, (String, u32)>; }}\nimpl EmptyIter for Vec<(String, u32)> {{ fn iter(&self) -> std::slice::Iter<'_, (String, u32)> {{ self.as_slice()[0..0].iter() }} }}"
            ),
        ),
        (
            "foreign extension trait is unread",
            format!("use external::VectorTools;\n{direct}"),
        ),
        (
            "implicit iterator prelude disabled",
            format!("#![no_implicit_prelude]\n{direct}"),
        ),
        ("computed field", direct.replace(data, "unknown_items()")),
        (
            "computed element",
            direct.replace(", 30)", ", unknown_price())"),
        ),
        (
            "helper has an unresolved prefix",
            direct.replace("        Cart {", "        setup();\n        Cart {"),
        ),
        (
            "helper has alternate exit",
            direct.replace(
                "        Cart {",
                "        if skip() { return Cart { items: vec![] }; }\n        Cart {",
            ),
        ),
        (
            "duplicate helper",
            format!("{direct}\nmod other {{ fn fixture() {{}} }}"),
        ),
        (
            "helper declaration gated",
            direct.replace(
                "    fn fixture()",
                "    #[cfg(feature = \"other\")]\n    fn fixture()",
            ),
        ),
        (
            "macro vec rebound",
            format!("macro_rules! vec {{ ($($t:tt)*) => {{ Vec::new() }}; }}\n{direct}"),
        ),
        (
            "numeric source is not literal",
            direct.replace(", 12)", ", 3 * 4)"),
        ),
        (
            "wrong tuple component",
            direct
                .replace("(String, u32)", "(u32, u32)")
                .replace(data, "vec![(30, unknown_price()), (12, unknown_price())]"),
        ),
        (
            "unrelated nonempty field",
            direct
                .replace(
                    "pub items: Vec<(String, u32)>,",
                    "pub items: Vec<(String, u32)>,\n    pub spare: Vec<(String, u32)>,",
                )
                .replace(data, &format!("vec![], spare: {data}")),
        ),
        (
            "helper locally rebound",
            cart_source(
                "        let fixture = || Cart { items: vec![] };\n        assert_eq!(fixture().total(), 0);",
            ),
        ),
        (
            "receiver changed after fixture",
            cart_source(
                "        let mut cart = fixture();\n        cart.items.clear();\n        assert_eq!(cart.total(), 0);",
            ),
        ),
        (
            "receiver alias",
            cart_source(
                "        let original = fixture();\n        let cart = original;\n        assert_eq!(cart.total(), 42);",
            ),
        ),
        (
            "deferred assertion",
            cart_source("        let _deferred = || assert_eq!(fixture().total(), 42);"),
        ),
    ] {
        let line = source
            .lines()
            .position(|line| line.contains("self.items.iter()"))
            .ok_or_else(|| format!("{label}: missing changed tail"))?
            + 1;
        let edit = diff(
            line,
            "        self.items.iter().map(|(_, p)| p).sum()",
            "        self.items.iter().map(|(_, price)| price).sum()",
        );
        let findings = findings_on(&source, &edit, line)?;
        assert!(
            findings
                .iter()
                .all(|finding| finding.class != ExposureClass::Exposed),
            "{label}: unresolved fixture received credit: {findings:?}"
        );
    }
    Ok(())
}
