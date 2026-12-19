//! End-to-end witness for #9072: a `use <crate>::*;` at the top of an
//! integration test must not hide which module a qualified call names, so a
//! test of `b::value` is not credited to a changed `a::value`.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const LIB: &str = "pub mod a {\n    pub fn value(x: i32) -> i32 { x + 2 }\n}\n\npub mod b {\n    pub fn value(x: i32) -> i32 { x + 2 }\n}\n";

/// The findings on line 2 of `src/lib.rs` (`a::value`, changed from `x + 1`
/// to `x + 2`) when the integration test is `test`.
fn findings(test: &str) -> Result<Vec<Finding>, String> {
    findings_in(LIB, test)
}

/// Like [`findings`] with a different `lib`; its line 2 is the changed one.
fn findings_in(lib: &str, test: &str) -> Result<Vec<Finding>, String> {
    findings_changed(lib, Some(test), 2, "+ 2", "+ 1")
}

/// The findings on 1-based `line` of `src/lib.rs` when the integration test is
/// `test` (none when the lib carries its own tests). The diff turns the old
/// fragment `old` of that line into the new fragment `new`.
fn findings_changed(
    lib: &str,
    test: Option<&str>,
    line: usize,
    new: &str,
    old: &str,
) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-glob-call-identity-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"globs\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    if let Some(test) = test {
        write("tests/api.rs", test)?;
    }
    let lines = lib.lines().collect::<Vec<_>>();
    let changed = line
        .checked_sub(1)
        .and_then(|at| lines.get(at))
        .ok_or_else(|| format!("lib has a line {line}"))?;
    let before = lines
        .iter()
        .take(line - 1)
        .fold(String::new(), |mut text, line| {
            text.push_str(&format!(" {line}\n"));
            text
        });
    let rest = lines
        .iter()
        .skip(line)
        .map(|line| format!(" {line}\n"))
        .collect::<String>();
    let old_line = changed.replace(new, old);
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{before}-{old_line}\n+{changed}\n{rest}",
        count = lines.len(),
    );
    write("diff.patch", &diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    Ok(output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect())
}

fn return_value(findings: &[Finding]) -> Result<&Finding, String> {
    findings
        .iter()
        .find(|finding| finding.probe.family.as_str() == "return_value")
        .ok_or_else(|| format!("no return_value finding in {findings:?}"))
}

fn relates_a_test(finding: &Finding) -> bool {
    !finding.related_tests.is_empty()
}

#[test]
fn a_glob_import_does_not_credit_a_test_of_the_other_module() -> Result<(), String> {
    for call in ["b::value(1)", "globs::b::value(1)"] {
        let findings = findings(&format!(
            "use globs::*;\n\n#[test]\nfn other_module() {{\n    assert_eq!({call}, 3);\n}}\n"
        ))?;
        let finding = return_value(&findings)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "`{call}` names b::value: {finding:?}"
        );
        assert!(!relates_a_test(finding), "{finding:?}");
    }
    Ok(())
}

#[test]
fn a_glob_import_keeps_the_credit_for_a_test_of_the_changed_module() -> Result<(), String> {
    // Control: the same preamble and a call of the changed module.
    for call in ["a::value(1)", "globs::a::value(1)"] {
        let findings = findings(&format!(
            "use globs::*;\n\n#[test]\nfn changed_module() {{\n    assert_eq!({call}, 3);\n}}\n"
        ))?;
        let finding = return_value(&findings)?;
        assert!(relates_a_test(finding), "`{call}`: {finding:?}");
    }
    Ok(())
}

/// A raw identifier declares the same Rust name as its ordinary spelling.
#[test]
fn a_raw_named_rival_and_the_real_owner_keep_distinct_reach() -> Result<(), String> {
    for rival in ["weight", "r#weight"] {
        let lib = format!(
            "pub fn weight(x: u32) -> u32 {{\n    x + 2\n}}\npub mod m {{ pub fn {rival}(_: u32) -> u32 {{ 6 }} }}\n"
        );
        for (import, class, reach, count) in [
            (
                "globs::m::weight",
                ExposureClass::StaticUnknown,
                "unknown",
                0,
            ),
            ("globs::weight", ExposureClass::Exposed, "yes", 1),
        ] {
            let test = format!(
                "use {import};\n#[test]\nfn weighs() {{\n    assert_eq!(weight(4), 6);\n}}\n"
            );
            let findings = findings_in(&lib, &test)?;
            let [finding] = findings.as_slice() else {
                return Err(format!(
                    "{rival} / {import}: expected one finding, got {findings:?}"
                ));
            };
            assert_eq!(finding.probe.family.as_str(), "return_value");
            assert_eq!(finding.class, class, "{rival} / {import}");
            assert_eq!(
                finding.ripr.reach.state.as_str(),
                reach,
                "{rival} / {import}"
            );
            assert_eq!(finding.related_tests.len(), count, "{rival} / {import}");
        }
    }
    Ok(())
}

/// One counting site: `lib` and `test` without a same-named rival (the
/// control), then with `rival` (a `fn {R}` in another module) added to the lib
/// and `rival_test` replacing the test. `{R}` is `owner`, then `r#owner`.
struct RivalRow {
    site: &'static str,
    lib: &'static str,
    rival: &'static str,
    lib_tail: &'static str,
    test: Option<&'static str>,
    rival_test: Option<&'static str>,
    /// The changed fragment and its old spelling, on the first line holding it.
    changed: (&'static str, &'static str),
    control: &'static [&'static str],
    withheld: &'static [&'static str],
}

fn row_classes(row: &RivalRow, spelling: Option<&str>) -> Result<Vec<String>, String> {
    let lib = match spelling {
        None => format!("{}{}", row.lib, row.lib_tail),
        Some(name) => format!(
            "{}{}{}",
            row.lib,
            row.rival.replace("{R}", name),
            row.lib_tail
        ),
    };
    let test = match (spelling, row.rival_test) {
        (Some(name), Some(rival_test)) => Some(rival_test.replace("{R}", name)),
        _ => row.test.map(str::to_string),
    };
    let line = lib
        .lines()
        .position(|line| line.contains(row.changed.0))
        .map(|at| at + 1)
        .ok_or_else(|| format!("{}: no changed line", row.site))?;
    let findings = findings_changed(&lib, test.as_deref(), line, row.changed.0, row.changed.1)?;
    let mut classes: Vec<String> = findings
        .iter()
        .map(|finding| format!("{:?}", finding.class))
        .collect();
    classes.sort();
    Ok(classes)
}

/// #19605: every rival or uniqueness count compares function names without the
/// optional `r#`, so a raw-spelled rival withholds credit exactly as a plain
/// one does, and the owner-only control keeps its credit.
#[test]
fn a_raw_named_rival_withholds_credit_like_a_plain_one_at_each_counting_site() -> Result<(), String>
{
    let owner = "pub fn owner(x: u32) -> u32 {\n    x + 2\n}\n";
    let rows = [
        // `local_rival_module_reading`: the test file's own module is the rival.
        RivalRow {
            site: "call_identity local rival module",
            lib: owner,
            rival: "",
            lib_tail: "",
            test: Some("use globs::owner;\n#[test]\nfn t() {\n    assert_eq!(owner(4), 6);\n}\n"),
            rival_test: Some(
                "mod local {\n    pub fn {R}(_x: u32) -> u32 {\n        6\n    }\n}\n#[test]\nfn t() {\n    assert_eq!(local::owner(4), 6);\n}\n",
            ),
            changed: ("x + 2", "x + 1"),
            control: &["Exposed"],
            withheld: &["ReachableUnrevealed"],
        },
        // `SpelledPathIdentities::settles`: a renaming import beside a local rival.
        RivalRow {
            site: "call_identity renamed import",
            lib: owner,
            rival: "",
            lib_tail: "",
            test: Some(
                "use globs::owner as dt;\n#[test]\nfn t() {\n    assert_eq!(dt(4), 6);\n}\n",
            ),
            rival_test: Some(
                "use globs::owner as dt;\nmod local {\n    pub fn {R}(_x: u32) -> u32 {\n        6\n    }\n}\n#[test]\nfn t() {\n    assert_eq!(dt(4), 6);\n}\n",
            ),
            changed: ("x + 2", "x + 1"),
            control: &["Exposed"],
            withheld: &["NoStaticPath"],
        },
        // `same_file_binding_helpers`: the owner's name count.
        RivalRow {
            site: "binding_return_flow owner count",
            lib: "pub fn helper(x: i64) -> i64 {\n    x / 9\n}\npub fn score(amount: i64) -> i64 {\n    let result = helper(amount * 8);\n    result\n}\n",
            rival: "pub mod m {\n    pub fn {R}(_x: i64) -> i64 {\n        0\n    }\n}\n",
            lib_tail: "#[cfg(test)]\nmod t {\n    use super::*;\n    #[test]\n    fn t() {\n        assert_eq!(score(10), 10);\n    }\n}\n",
            test: None,
            rival_test: None,
            changed: ("amount * 8", "amount * 9"),
            control: &["Exposed"],
            withheld: &["StaticUnknown"],
        },
        // `tuple_match::direct`: the owner must be the only function of its name.
        RivalRow {
            site: "tuple_match direct owner count",
            lib: "pub fn pick(a: bool, b: bool) -> &'static str {\n    match (a, b) {\n        (true, true) => \"both\",\n        (true, false) => \"first_v2\",\n        (false, true) => \"second\",\n        (false, false) => \"none\",\n    }\n}\n",
            rival: "pub mod m {\n    pub fn {R}(_a: bool, _b: bool) -> &'static str {\n        \"x\"\n    }\n}\n",
            lib_tail: "",
            test: Some(
                "use globs::pick;\n#[test]\nfn picks_first() {\n    assert_eq!(pick(true, false), \"first_v2\");\n}\n",
            ),
            rival_test: None,
            changed: ("first_v2", "first_v1"),
            // RIPR-SPEC-0229 (#17419): `pick(true, false)` selects the changed
            // `(true, false)` arm and pins its exact value, so the arm probe is
            // exposed too; a rival withholds both.
            control: &["Exposed", "Exposed"],
            withheld: &["WeaklyExposed", "WeaklyExposed"],
        },
        // `tuple_match_derived`: the same count for the derived-local shape.
        RivalRow {
            site: "tuple_match_derived owner count",
            lib: DERIVED_LIB,
            rival: "pub mod m {\n    pub fn {R}(_x: u32) -> u32 {\n        0\n    }\n}\n",
            lib_tail: "",
            test: Some(DERIVED_TEST),
            rival_test: None,
            changed: ("request_identity_v2", "request_identity_v1"),
            control: &["Exposed", "WeaklyExposed"],
            withheld: &["WeaklyExposed", "WeaklyExposed"],
        },
        // `PointerMaskGate::for_owner`: a pointer pin of a masked cast.
        RivalRow {
            site: "mask_pin pointer gate owner count",
            lib: "pub fn low(n: u32) -> u8 {\n    (n & 0xff) as u8\n}\n",
            rival: "pub mod m {\n    pub fn {R}(_n: u32) -> u8 {\n        0\n    }\n}\n",
            lib_tail: "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pointer_mask() {\n        let f: fn(u32) -> u8 = low;\n        assert_eq!(f(255), 255);\n    }\n}\n",
            test: None,
            rival_test: None,
            changed: ("(n & 0xff) as u8", "n as u8"),
            control: &["Exposed"],
            withheld: &["WeaklyExposed"],
        },
    ];
    for row in &rows {
        // The rival's name is the owner's own: `owner`, `score`, `pick`, ...
        let name = match row.site {
            site if site.starts_with("call_identity") => "owner",
            "binding_return_flow owner count" => "score",
            "tuple_match direct owner count" => "pick",
            "tuple_match_derived owner count" => "terminalize_proof",
            _ => "low",
        };
        assert_eq!(
            row_classes(row, None)?,
            row.control,
            "{}: control",
            row.site
        );
        for spelling in [name.to_string(), format!("r#{name}")] {
            assert_eq!(
                row_classes(row, Some(&spelling))?,
                row.withheld,
                "{}: rival `{spelling}`",
                row.site
            );
        }
    }
    Ok(())
}

const DERIVED_LIB: &str = r#"use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub struct Receipt {
    pub id: String,
}

pub fn terminalize_proof<'a>(
    receipts: &'a [Receipt],
    receipt_request_ids: &BTreeMap<String, Vec<String>>,
    request_set: &BTreeSet<String>,
    task_id: &str,
) -> Vec<(&'a Receipt, &'static str)> {
    receipts
        .iter()
        .filter_map(|receipt| {
            let request_identity_matches = receipt_request_ids
                .get(&receipt.id)
                .is_some_and(|receipt_requests| {
                    receipt_requests
                        .iter()
                        .any(|request_id| request_set.contains(request_id.as_str()))
                });
            let task_identity_matches = receipt.id == task_id;
            let relation = match (request_identity_matches, task_identity_matches) {
                (true, true) => "request_and_task_identity",
                (true, false) => "request_identity_v2",
                (false, true) => "task_identity",
                (false, false) => return None,
            };
            Some((receipt, relation))
        })
        .collect()
}
"#;
const DERIVED_TEST: &str = r#"use globs::{Receipt, terminalize_proof};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn request_only_projection_observes_join() {
    let receipts = vec![Receipt { id: "receipt-1".to_string() }];
    let mut receipt_request_ids = BTreeMap::new();
    receipt_request_ids.insert(
        "receipt-1".to_string(),
        vec!["request-1".to_string()],
    );
    let request_set = BTreeSet::from(["request-1".to_string()]);

    let terminal = terminalize_proof(
        &receipts,
        &receipt_request_ids,
        &request_set,
        "different-task",
    );

    assert_eq!(terminal.len(), 1);
    assert_eq!(terminal[0].0.id, "receipt-1");
    assert_eq!(terminal[0].1, "request_identity_v2");
}
"#;

#[test]
fn a_dependency_glob_still_leaves_the_call_unsettled() -> Result<(), String> {
    // Control: `b` may come from the dependency's glob, so nothing is dropped.
    let findings = findings(
        "use other_dep::*;\n\n#[test]\nfn unknown() {\n    assert_eq!(b::value(1), 3);\n}\n",
    )?;
    assert!(relates_a_test(return_value(&findings)?), "{findings:?}");
    Ok(())
}

/// The owner is `x::b::render` (line 2); `b::render` is a rival at the root.
const NESTED_LIB: &str = "pub mod x {\n    pub mod b { pub fn render(v: i32) -> i32 { v + 2 } }\n}\n\npub mod b {\n    pub fn render(v: i32) -> i32 { v + 2 }\n}\n";

fn render_finding(lib: &str, test: &str) -> Result<Finding, String> {
    let findings = findings_in(lib, test)?;
    return_value(&findings).cloned()
}

#[test]
fn an_outer_import_of_the_rival_does_not_hide_a_glob_bound_owner_call() -> Result<(), String> {
    // `b` is bound by the glob in the innermost module scope and by an
    // explicit import of the rival further out. The glob is closer, so the
    // call names the owner; ripr must not settle it on the rival.
    let finding = render_finding(
        NESTED_LIB,
        "use globs::b;\n\nmod tests {\n    use super::*;\n    use globs::x::*;\n\n    #[test]\n    fn check() {\n        assert_eq!(b::render(1), 3);\n    }\n}\n",
    )?;
    assert!(relates_a_test(&finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_glob_bound_rival_call_is_still_dropped_without_an_outer_import() -> Result<(), String> {
    // Control: the glob names the root, so `b::render` is the rival.
    let finding = render_finding(
        NESTED_LIB,
        "use globs::*;\n\n#[test]\nfn check() {\n    assert_eq!(b::render(1), 3);\n}\n",
    )?;
    assert!(!relates_a_test(&finding), "{finding:?}");
    Ok(())
}

#[test]
/// #19605 follow-up: a `macro_rules!` body rival withholds returned-binding credit.
#[test]
fn raw_owner_plain_call_and_macro_body_rival_match_plain_controls() -> Result<(), String> {
    let score_lib = "pub fn helper(x: i64) -> i64 {\n    x / 9\n}\npub fn score(amount: i64) -> i64 {\n    let result = helper(amount * 8);\n    result\n}\n";
    let score_test = "#[cfg(test)]\nmod t {\n    use super::*;\n    #[test]\n    fn t() {\n        assert_eq!(score(10), 10);\n    }\n}\n";
    for rival in [
        "",
        "macro_rules! declare_rival { () => { pub fn score(_: i64) -> i64 { 0 } }; }\ndeclare_rival!();\n",
        "macro_rules! declare_rival { () => { pub fn r#score(_: i64) -> i64 { 0 } }; }\ndeclare_rival!();\n",
    ] {
        let lib = format!("{score_lib}{rival}{score_test}");
        let line = lib
            .lines()
            .position(|line| line.contains("amount * 8"))
            .map(|at| at + 1)
            .ok_or("score changed line")?;
        let findings = findings_changed(&lib, None, line, "amount * 8", "amount * 9")?;
        let control = rival.is_empty();
        if control {
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].class, ExposureClass::Exposed);
        } else {
            assert!(
                findings
                    .iter()
                    .all(|finding| finding.class != ExposureClass::Exposed),
                "rival `{rival}`: {findings:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_rebound_crate_name_does_not_make_a_glob_prefix_the_owners_crate() -> Result<(), String> {
    // `globs` here is `other_dep`, so `b` comes from a foreign glob and the
    // call may name the owner: nothing may be dropped.
    let finding = render_finding(
        NESTED_LIB,
        "use other_dep as globs;\nuse globs::*;\n\n#[test]\nfn check() {\n    assert_eq!(b::render(1), 3);\n}\n",
    )?;
    assert!(relates_a_test(&finding), "{finding:?}");
    Ok(())
}
