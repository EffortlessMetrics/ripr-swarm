#![cfg(feature = "lang-rust")]
//! An edited attribute that can change behavior is disclosed as not judged
//! instead of reading as a run with nothing to check (#21700).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const NOT_JUDGED: &str = "attribute_change_not_judged";

const BASE: &str = r#"#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("Zero is not a valid parameter step")]
    ZeroStep,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Row {
    #[serde(rename = "exit_codes")]
    pub codes: u32,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "run_time"
    )]
    pub time: Option<u32>,
    pub extra: u32,
}

pub struct Cli {
    #[arg(long = "runs")]
    pub runs: u32,
}

#[cfg(feature = "a")]
pub fn gated() -> u32 {
    1
}

#[inline]
pub fn hinted() -> u32 {
    2
}

#[doc = "old words"]
#[deny(dead_code)]
#[must_use]
pub fn documented() -> u32 {
    3
}

#[cfg_attr(docsrs, doc(cfg(feature = "a")))]
pub fn labelled() -> u32 {
    4
}

wrapped! {
    #[error("inside a macro call")]
    pub struct Wrapped;
}

pub fn helper() -> u32 {
    5
}

#[cfg(test)]
mod tests {
    #[test]
    #[should_panic(expected = "boom")]
    fn panics() {
        panic!("boom");
    }
}
"#;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A one-hunk unified diff of `src/lib.rs`.
fn diff(before: &str, after: &str) -> String {
    let old = before.lines().collect::<Vec<_>>();
    let new = after.lines().collect::<Vec<_>>();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let start = prefix.saturating_sub(3);
    let (old_end, new_end) = (
        (old.len() - suffix + 3).min(old.len()),
        (new.len() - suffix + 3).min(new.len()),
    );
    let mut out = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{},{} +{},{} @@\n",
        start + 1,
        old_end - start,
        start + 1,
        new_end - start
    );
    let mut push = |sign: char, lines: &[&str]| {
        for line in lines {
            out.push(sign);
            out.push_str(line);
            out.push('\n');
        }
    };
    push(' ', &old[start..prefix]);
    push('-', &old[prefix..old.len() - suffix]);
    push('+', &new[prefix..new.len() - suffix]);
    push(' ', &old[old.len() - suffix..old_end]);
    out
}

fn render(after: &str, format: OutputFormat) -> Result<String, String> {
    render_between(BASE, after, format)
}

fn render_between(before: &str, after: &str, format: OutputFormat) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-attribute-edits-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &fixture.0;
    let io = |error: std::io::Error| error.to_string();
    std::fs::create_dir_all(root.join("src")).map_err(io)?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"attrs\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\na = []\nb = []\n",
    )
    .map_err(io)?;
    std::fs::write(root.join("src/lib.rs"), after).map_err(io)?;
    std::fs::write(root.join("diff.patch"), diff(before, after)).map_err(io)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format,
        ..CheckInput::default()
    })?;
    render_check(&output, &format)
}

fn edited(from: &str, to: &str) -> Result<String, String> {
    if !BASE.contains(from) {
        return Err(format!("the base source lacks {from:?}"));
    }
    Ok(BASE.replacen(from, to, 1))
}

fn limitation_details(after: &str) -> Result<Vec<String>, String> {
    let report: serde_json::Value = serde_json::from_str(&render(after, OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let outcome = &report["analysis_outcome"];
    let limitations = outcome["outcome"]["limitations"]
        .as_array()
        .ok_or("limitations missing")?;
    let details = limitations
        .iter()
        .filter_map(|limitation| limitation["bounded_detail"].as_str())
        .filter(|detail| detail.starts_with(NOT_JUDGED))
        .map(str::to_string)
        .collect::<Vec<_>>();
    if !details.is_empty() && outcome["analysis_complete"] != false {
        return Err("an unjudged attribute must leave the analysis incomplete".to_string());
    }
    Ok(details)
}

#[test]
fn behavior_bearing_attribute_edits_are_not_judged() -> Result<(), String> {
    let cases = [
        ("parameter step", "step", "`error` line 3"),
        ("\"exit_codes\"", "\"exitCodes\"", "`serde` line 9"),
        (
            "rename = \"run_time\"",
            "rename = \"elapsed\"",
            "`serde` line 13",
        ),
        (
            "    pub extra",
            "    #[serde(default)]\n    pub extra",
            "`serde` line 16",
        ),
        ("long = \"runs\"", "long = \"num-runs\"", "`arg` line 20"),
        (
            "Debug, Clone, serde",
            "Clone, serde",
            "`derive(Debug)` removed, old line 7",
        ),
        (
            "Debug, Clone, serde",
            "Debug, Clone, PartialEq, serde",
            "`derive(PartialEq)` line 7",
        ),
        (
            "feature = \"a\")]\npub fn",
            "feature = \"b\")]\npub fn",
            "`cfg` line 24",
        ),
        ("pub fn helper", "#[cfg(test)]\npub fn helper", "`cfg` line"),
        ("pub fn helper", "#[repr(C)]\npub fn helper", "`repr` line"),
        (
            "doc(cfg(feature = \"a\"))",
            "must_use, inline(always), no_mangle",
            "`cfg_attr` line",
        ),
        ("inside a macro call", "inside the macro", "`error` line"),
        (
            "    ZeroStep,\n",
            "    ZeroStep,\n    #[error(\"new\")]\n    Other,\n",
            "`error` line 5",
        ),
    ];
    for (from, to, expected) in cases {
        let details = limitation_details(&edited(from, to)?)?;
        assert!(
            details.len() == 1 && details[0].contains(expected),
            "{from:?} -> {to:?}: expected {expected}, got {details:?}"
        );
    }
    Ok(())
}

#[test]
fn inert_and_behavior_neutral_edits_stay_a_no_behavior_run() -> Result<(), String> {
    let cases = [
        ("old words", "new words"),
        ("deny(dead_code)", "deny(dead_code, unused)"),
        ("#[must_use]", "#[must_use = \"read it\"]"),
        ("#[inline]", "#[inline(always)]"),
        ("doc(cfg(feature = \"a\"))", "doc(cfg(feature = \"b\"))"),
        ("Debug, Clone, serde", "Clone, Debug, serde"),
        // `Clone` and `Copy` write no output and change no result.
        ("Debug, Clone, serde", "Debug, serde"),
        ("Debug, Clone, serde", "Debug, Clone, Copy, serde"),
        (
            "pub struct Cli {",
            "#[derive(std::clone::Clone, Copy)]\npub struct Cli {",
        ),
        (
            "        skip_serializing_if = \"Option::is_none\",\n        rename = \"run_time\"\n",
            "        skip_serializing_if = \"Option::is_none\", rename = \"run_time\",\n",
        ),
        // The item is renamed; its `cfg` line is not in the diff.
        ("pub fn gated()", "pub fn gated_by_feature()"),
        // A new item above one with the same `derive` line: the diff keeps that
        // line as context inside the added item.
        (
            "pub struct Row {",
            "pub struct Added(#[serde(skip)] u32);\n\n#[derive(Debug, Clone, serde::Serialize)]\npub struct Row {",
        ),
        // A wholly new item has no earlier behavior to change.
        (
            "pub fn helper",
            "#[derive(Debug, serde::Serialize)]\npub struct Added {\n    #[serde(rename = \"n\")]\n    pub name: u32,\n}\n\npub fn helper",
        ),
    ];
    for (from, to) in cases {
        let details = limitation_details(&edited(from, to)?)?;
        assert!(details.is_empty(), "{from:?} -> {to:?}: {details:?}");
    }
    Ok(())
}

/// `after` against `before`, both written out whole.
fn details_between(before: &str, after: &str) -> Result<Vec<String>, String> {
    let report: serde_json::Value =
        serde_json::from_str(&render_between(before, after, OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    Ok(report["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .ok_or("limitations missing")?
        .iter()
        .filter_map(|limitation| limitation["bounded_detail"].as_str())
        .filter(|detail| detail.starts_with(NOT_JUDGED))
        .map(str::to_string)
        .collect())
}

const TWINS: &str = r#"#[cfg(feature = "a")]
pub fn f() -> u32 {
    1
}
#[cfg(not(feature = "a"))]
pub fn f() -> u32 {
    2
}
"#;

const STATEMENTS: &str = r#"pub fn run() {
    #[cfg(feature = "a")]
    first();
    second();
}
fn first() {}
fn second() {}
"#;

const ARMS: &str = r#"pub fn f(x: (u32, u32)) -> u32 {
    match x {
        #[cfg(feature = "a")]
        (_, _) if x.0 > 1 => 2,
        (_, _) if x.1 > 1 => 3,
        _ => 4,
    }
}
"#;

const FIELDS: &str = r#"#[cfg(feature = "a")]
pub struct S {
    #[serde(rename = "x")]
    pub a: u32,
}
#[cfg(not(feature = "a"))]
pub struct S {
    pub a: u32,
}
"#;

#[test]
fn an_attribute_moved_between_holders_with_one_path_is_not_judged() -> Result<(), String> {
    let swapped = TWINS
        .replace("(feature = \"a\")]", "(TMP)]")
        .replace("not(feature = \"a\")", "feature = \"a\"")
        .replace("(TMP)]", "(not(feature = \"a\"))]");
    let cases = [
        (
            STATEMENTS,
            STATEMENTS.replace(
                "    #[cfg(feature = \"a\")]\n    first();\n    second();",
                "    first();\n    #[cfg(feature = \"a\")]\n    second();",
            ),
            "`cfg` line 3",
        ),
        // The diff can keep the attribute and move the statement instead.
        (
            STATEMENTS,
            STATEMENTS.replace(
                "    #[cfg(feature = \"a\")]\n    first();\n    second();",
                "    #[cfg(feature = \"a\")]\n    second();\n    first();",
            ),
            "`cfg` line 2",
        ),
        (TWINS, swapped, "`cfg` line 1, `cfg` line 5"),
        (
            ARMS,
            ARMS.replace(
                "        #[cfg(feature = \"a\")]\n        (_, _) if x.0 > 1 => 2,\n",
                "        (_, _) if x.0 > 1 => 2,\n        #[cfg(feature = \"a\")]\n",
            ),
            "`cfg` line 4",
        ),
        (
            FIELDS,
            FIELDS
                .replace("    #[serde(rename = \"x\")]\n", "")
                .replace(
                    "not(feature = \"a\"))]\npub struct S {\n",
                    "not(feature = \"a\"))]\npub struct S {\n    #[serde(rename = \"x\")]\n",
                ),
            "`serde`",
        ),
    ];
    for (before, after, expected) in cases {
        assert_ne!(before, after);
        let details = details_between(before, &after)?;
        assert!(
            details.len() == 1 && details[0].contains(expected),
            "{after}: expected {expected}, got {details:?}"
        );
    }
    Ok(())
}

#[test]
fn an_unchanged_attribute_that_lands_on_another_holder_is_not_judged() -> Result<(), String> {
    let helper = "pub fn p() {}\n#[cfg(test)]\nfn helper() -> u32 { 1 }\n";
    let gated_use = "#[cfg(test)]\nuse std::fmt;\npub fn b() -> u32 { 1 }\n";
    let modules = "#[cfg(feature = \"a\")]\nmod a;\nmod b;\n";
    let unix = "#[cfg(unix)]\nmod a;\nmod b;\n";
    let uses = "#[cfg(unix)]\nuse std::fmt;\npub use std::io;\n";
    let cases = [
        (
            helper,
            helper.replace("#[cfg(test)]\n", "#[cfg(test)]\nuse std::fmt;\n"),
            "`cfg` line 2",
        ),
        (
            gated_use,
            gated_use.replace("use std::fmt;\n", ""),
            "`cfg` removed, old line 1",
        ),
        (
            modules,
            modules.replace("mod a;\n", ""),
            "`cfg` removed, old line 1",
        ),
        (
            unix,
            unix.replace("#[cfg(unix)]\n", "#[cfg(unix)]\nmod c;\n"),
            "`cfg` line 1",
        ),
        (
            uses,
            uses.replace("#[cfg(unix)]\n", "#[cfg(unix)]\nuse std::env;\n"),
            "`cfg` line 1",
        ),
    ];
    for (before, after, expected) in cases {
        assert_ne!(before, after);
        let details = details_between(before, &after)?;
        assert!(
            details.len() == 1 && details[0].contains(expected),
            "{after}: expected {expected}, got {details:?}"
        );
    }
    // The same shapes inside a test module stay test-only edits.
    let tests = "pub fn p() {}\n#[cfg(test)]\nmod tests {\n    #[ignore]\n    #[test]\n    \
                 fn a() {}\n    #[test]\n    fn b() {}\n}\n";
    let after = tests.replace("fn a() {}\n    #[test]\n    ", "");
    assert_ne!(tests, after);
    let details = details_between(tests, &after)?;
    assert!(details.is_empty(), "{after}: {details:?}");
    Ok(())
}

#[test]
fn a_long_attribute_list_ends_on_an_entry_and_counts_the_rest() -> Result<(), String> {
    let fields = (0..30)
        .map(|at| format!("    #[serde(rename = \"a{at}\")]\n    pub f{at}: u32,\n"))
        .collect::<String>();
    let before = format!("pub struct S {{\n{fields}}}\n");
    let details = details_between(&before, &before.replace("rename = \"a", "rename = \"b"))?;
    let [detail] = details.as_slice() else {
        return Err(format!("one limitation expected: {details:?}"));
    };
    assert!(detail.chars().count() <= 512, "{detail}");
    let (listed, rest) = detail.rsplit_once(" and ").ok_or("no rest count")?;
    let rest = rest
        .strip_suffix(" more")
        .and_then(|count| count.parse::<usize>().ok())
        .ok_or_else(|| format!("no rest count: {detail}"))?;
    assert_eq!(
        listed.matches("`serde` line ").count() + rest,
        30,
        "{detail}"
    );
    Ok(())
}

#[test]
fn editing_only_what_an_attribute_is_on_records_nothing() -> Result<(), String> {
    let one_line = "#[cfg(feature = \"a\")]\npub fn f() -> u32 { 1 }\n\
                    #[cfg(not(feature = \"a\"))]\npub fn f() -> u32 { 2 }\n";
    let inline = "pub fn run() {\n    #[cfg(feature = \"a\")] g(1);\n}\nfn g(_: u32) {}\n";
    let cases = [
        (TWINS, TWINS.replace("    1\n", "    3\n")),
        (TWINS, TWINS.replace("    2\n", "    3\n")),
        (TWINS, TWINS.replacen("u32", "u64", 1)),
        (one_line, one_line.replace("{ 1 }", "{ 3 }")),
        (inline, inline.replace("g(1)", "g(2)")),
        (
            STATEMENTS,
            STATEMENTS.replace("    first();", "    first( );"),
        ),
        (ARMS, ARMS.replace("=> 2,", "=> 5,")),
        (FIELDS, FIELDS.replacen("pub a: u32", "pub a: u64", 1)),
        // A renamed holder leaves its attribute nowhere else.
        (ARMS, ARMS.replace("pub fn f(", "pub fn g(")),
        (FIELDS, FIELDS.replacen("pub a: u32", "pub renamed: u32", 1)),
    ];
    for (before, after) in cases {
        assert_ne!(before, after);
        let details = details_between(before, &after)?;
        assert!(details.is_empty(), "{after}: {details:?}");
    }
    Ok(())
}

#[test]
fn tool_attributes_and_rooted_std_paths_are_inert() -> Result<(), String> {
    let before = "use ::std::clone::Clone;\npub struct S;\n";
    for attribute in [
        "#[rustfmt::skip]",
        "#[clippy::msrv = \"1.70\"]",
        "#[diagnostic::on_unimplemented(message = \"x\")]",
        "#[cfg_attr(rustfmt, rustfmt::skip)]",
        "#[cfg_attr(feature = \"a\", rustfmt::skip)]",
        "#[derive(Clone)]",
        "#[derive(::std::clone::Clone)]",
    ] {
        let after = before.replace("pub struct S;", &format!("{attribute}\npub struct S;"));
        let details = details_between(before, &after)?;
        assert!(details.is_empty(), "{attribute}: {details:?}");
    }
    // Neither a path under `cfg_attr` nor an import from elsewhere is assumed.
    for (before, attribute) in [
        (before, "#[cfg_attr(feature = \"a\", serde::rename)]"),
        ("use ::other::Clone;\npub struct S;\n", "#[derive(Clone)]"),
    ] {
        let after = before.replace("pub struct S;", &format!("{attribute}\npub struct S;"));
        assert_eq!(details_between(before, &after)?.len(), 1, "{attribute}");
    }
    let after = before.replace("pub struct S;", "#[unsafe(no_mangle)]\npub struct S;");
    let details = details_between(before, &after)?;
    assert!(
        details.len() == 1 && details[0].contains("`no_mangle`"),
        "{details:?}"
    );
    Ok(())
}

#[test]
fn an_imported_clone_derive_is_not_assumed_to_be_std() -> Result<(), String> {
    let after = edited("pub struct Cli {", "#[derive(Clone)]\npub struct Cli {")?;
    assert!(limitation_details(&after)?.is_empty());
    let after = format!("use recording::Clone;\n{after}");
    let details = limitation_details(&after)?;
    assert!(
        details.len() == 1 && details[0].contains("`derive(Clone)`"),
        "{details:?}"
    );
    Ok(())
}

#[test]
fn a_test_only_attribute_edit_keeps_the_evidence_only_disclosure() -> Result<(), String> {
    let after = edited("expected = \"boom\"", "expected = \"bo\"")?;
    assert!(limitation_details(&after)?.is_empty());
    assert!(render(&after, OutputFormat::Human)?.contains("Nothing to check: every changed"));
    Ok(())
}

#[test]
fn human_output_does_not_read_an_unjudged_attribute_as_clean() -> Result<(), String> {
    let after = edited("parameter step", "step")?;
    let human = render(&after, OutputFormat::Human)?;
    assert!(human.contains("(analysis incomplete)"), "{human}");
    assert!(human.contains(NOT_JUDGED), "{human}");
    assert!(!human.contains("analysis complete"), "{human}");
    let sarif = render(&after, OutputFormat::Sarif)?;
    assert!(sarif.contains(NOT_JUDGED), "{sarif}");
    Ok(())
}
