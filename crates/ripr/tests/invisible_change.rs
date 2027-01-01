//! End-to-end witness for a changed return expression that no related test
//! input can tell apart from its baseline (#8659): an exact assertion on the
//! owner is not a discriminator for a change its literal inputs never reach.

use ripr::domain::{Confidence, StageState};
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

/// `lib` is the changed `src/lib.rs` whose line 2 replaced `old`; `test` is
/// the integration test.
fn findings(lib: &str, old: &str, test: &str) -> Result<Vec<Finding>, String> {
    findings_at(lib, 2, old, test)
}

/// [`findings`] for a change on 1-based `line` of `lib`.
fn findings_at(lib: &str, line: usize, old: &str, test: &str) -> Result<Vec<Finding>, String> {
    findings_in_file("src/lib.rs", lib, line, old, test, &[])
}

fn findings_with_modules(
    lib: &str,
    line: usize,
    old: &str,
    test: &str,
    modules: &[(&str, &str)],
) -> Result<Vec<Finding>, String> {
    findings_in_file("src/lib.rs", lib, line, old, test, modules)
}

fn findings_in_file(
    path: &str,
    lib: &str,
    line: usize,
    old: &str,
    test: &str,
    other: &[(&str, &str)],
) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-invisible-change-{}-{sequence}",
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
        "[package]\nname = \"invisible\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(path, lib)?;
    for &(file, source) in other {
        write(file, source)?;
    }
    write("tests/it.rs", test)?;
    let lines = lib.lines().collect::<Vec<_>>();
    let new = line
        .checked_sub(1)
        .and_then(|index| lines.get(index))
        .ok_or_else(|| format!("lib has a line {line}"))?;
    let context = |range: std::ops::Range<usize>| {
        range
            .filter_map(|index| lines.get(index))
            .map(|line| format!(" {line}\n"))
            .collect::<String>()
    };
    let diff = format!(
        "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,{count} +1,{count} @@\n{}-{old}\n+{new}\n{}",
        context(0..line - 1),
        context(line..lines.len()),
        count = lines.len()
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
    of_family(findings, "return_value")
}

fn of_family<'a>(findings: &'a [Finding], family: &str) -> Result<&'a Finding, String> {
    findings
        .iter()
        .find(|finding| finding.probe.family.as_str() == family)
        .ok_or_else(|| format!("no {family} finding in {findings:?}"))
}

/// Whether the infection stage says the related tests' inputs agree on both
/// versions, in either wording (#8659, #15272).
fn reads_same_value(finding: &Finding) -> bool {
    finding
        .ripr
        .infect
        .summary
        .contains("evaluate to the same value")
}

const POW: &str = "pub fn backoff_ms(attempt: u32, base: u64) -> u64 {\n    base * 3u64.pow(attempt)\n}\n\npub fn tail() {}\n";
const POW_OLD: &str = "    base * 2u64.pow(attempt)";
const MIN: &str =
    "pub fn capped(attempt: u32) -> u32 {\n    attempt.min(6)\n}\n\npub fn tail() {}\n";
const MIN_OLD: &str = "    attempt.min(5)";

/// The class of the predicate finding on `f`, whose condition changed from
/// `>=` to `>` where `condition` holds `@`.
fn boundary(
    parameters: &str,
    condition: &str,
    body: &str,
) -> Result<(ExposureClass, bool), String> {
    let line = |operator: &str| format!("    if {} {{", condition.replace('@', operator));
    let lib = format!(
        "pub fn f({parameters}) -> i32 {{\n{}\n        1\n    }} else {{\n        2\n    }}\n}}\n",
        line(">")
    );
    let test = format!("use invisible::f;\n\n#[test]\nfn pinned() {{\n    {body}\n}}\n");
    let findings = findings(&lib, &line(">="), &test)?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.family == ripr::domain::ProbeFamily::Predicate)
        .ok_or_else(|| format!("premise: a predicate finding: {findings:?}"))?;
    let agrees = reads_same_value(finding)
        || finding
            .ripr
            .infect
            .summary
            .contains("the changed condition and its baseline give the same answer");
    Ok((finding.class.clone(), agrees))
}

const WITH_CHAR: &str = "c: char, n: i32";
const WITH_INTEGER: &str = "a: i32, n: i32";

#[test]
fn boundary_inputs_at_which_both_versions_agree_do_not_expose_the_change() -> Result<(), String> {
    // Each body passes on both versions, although each passes the boundary.
    for (parameters, condition, body) in [
        // #21280: a `char` parameter decides the call at the boundary.
        (
            WITH_CHAR,
            "c == 'a' && n @ 5",
            "assert_eq!(f('a', 9), 1);\n    assert_eq!(f('c', 5), 2);",
        ),
        (
            WITH_CHAR,
            "c == 'a' || n @ 5",
            "assert_eq!(f('a', 5), 1);\n    assert_eq!(f('z', 9), 1);",
        ),
        // #21289: the versions differ only at a larger value.
        (
            WITH_INTEGER,
            "a > 0 && n @ 50",
            "assert_eq!(f(1, 90), 1);\n    assert_eq!(f(0, 50), 2);",
        ),
        (
            WITH_INTEGER,
            "a > 0 || n @ 50",
            "assert_eq!(f(0, 90), 1);\n    assert_eq!(f(1, 50), 1);",
        ),
        (
            WITH_INTEGER,
            "a == 97 && n @ 5",
            "assert_eq!(f(97, 9), 1);\n    assert_eq!(f(99, 5), 2);",
        ),
        // #21302: the table passes the boundary only where `a` decides.
        (
            WITH_INTEGER,
            "a > 0 && n @ 5",
            "for (a, n, want) in [(0, 5, 2), (1, 9, 1)] {\n        assert_eq!(f(a, n), want);\n    }",
        ),
        (
            WITH_INTEGER,
            "a > 0 && n @ 5",
            "let cases = [(0, 5), (1, 0)];\n    for (a, n) in cases {\n        assert_eq!(f(a, n), 2);\n    }",
        ),
        (
            WITH_INTEGER,
            "a > 0 || n @ 5",
            "for (a, n) in [(1, 5), (0, 9)] {\n        assert!(f(a, n) == 1);\n    }",
        ),
        (
            WITH_CHAR,
            "c == 'a' && n @ 5",
            "for (c, n, want) in [('b', 5, 2), ('a', 9, 1)] {\n        assert_eq!(f(c, n), want);\n    }",
        ),
    ] {
        assert_eq!(
            boundary(parameters, condition, body)?,
            (ExposureClass::WeaklyExposed, true),
            "{condition}: {body}"
        );
    }
    Ok(())
}

#[test]
fn one_boundary_input_at_which_the_versions_differ_keeps_the_credit() -> Result<(), String> {
    for (parameters, condition, body) in [
        (
            WITH_CHAR,
            "c == 'a' && n @ 5",
            "assert_eq!(f('a', 5), 2);\n    assert_eq!(f('c', 5), 2);",
        ),
        (
            WITH_CHAR,
            "c == 'a' || n @ 5",
            "assert_eq!(f('a', 5), 1);\n    assert_eq!(f('z', 5), 2);",
        ),
        (
            WITH_INTEGER,
            "a > 0 && n @ 50",
            "assert_eq!(f(1, 50), 2);\n    assert_eq!(f(0, 50), 2);",
        ),
        (
            WITH_INTEGER,
            "a > 0 || n @ 50",
            "assert_eq!(f(0, 50), 2);\n    assert_eq!(f(1, 50), 1);",
        ),
        (
            WITH_INTEGER,
            "a > 0 && n @ 5",
            "for (a, n, want) in [(0, 5, 2), (1, 5, 2)] {\n        assert_eq!(f(a, n), want);\n    }",
        ),
    ] {
        assert_eq!(
            boundary(parameters, condition, body)?,
            (ExposureClass::Exposed, false),
            "{condition}: {body}"
        );
    }
    Ok(())
}

/// An edited comparison pairs with the assertion at its own boundary, wherever
/// it stands in the condition.
#[test]
fn a_boundary_test_of_the_second_comparison_is_credited() -> Result<(), String> {
    for (new, old, body, expected) in [
        (
            "a > 0 && n > 50",
            "a > 0 && n >= 50",
            "assert_eq!(f(1, 50), 2);",
            ExposureClass::Exposed,
        ),
        (
            "a > 0 || n > 50",
            "a > 0 || n >= 50",
            "assert_eq!(f(0, 50), 2);",
            ExposureClass::Exposed,
        ),
        (
            "a > 0 && n > 50",
            "a > 0 && n >= 50",
            "let got = f(1, 50);\n    assert_eq!(got, 2);",
            ExposureClass::Exposed,
        ),
        // `a > 0` decides, so both versions give the same answer.
        (
            "a > 0 && n > 50",
            "a > 0 && n >= 50",
            "assert_eq!(f(0, 50), 2);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "a > 0 || n > 50",
            "a > 0 || n >= 50",
            "assert_eq!(f(1, 50), 1);",
            ExposureClass::WeaklyExposed,
        ),
        // The boundary call has no assertion of its own.
        (
            "a > 0 && n > 50",
            "a > 0 && n >= 50",
            "f(1, 50);\n    assert_eq!(f(1, 90), 1);",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let lib = format!(
            "pub fn f(a: i32, n: i32) -> i32 {{\n    if {new} {{\n        1\n    }} else {{\n        2\n    }}\n}}\n"
        );
        let test = format!("use invisible::f;\n\n#[test]\nfn pinned() {{\n    {body}\n}}\n");
        let findings = findings(&lib, &format!("    if {old} {{"), &test)?;
        let class = findings
            .iter()
            .find(|finding| finding.probe.family == ripr::domain::ProbeFamily::Predicate)
            .map(|finding| finding.class.clone())
            .ok_or_else(|| format!("premise: a predicate finding: {findings:?}"))?;
        assert_eq!(class, expected, "{new}: {body}");
    }
    Ok(())
}

/// A call at which the condition differs sees nothing when it does not reach
/// the condition, or when both versions return one value.
#[test]
fn a_call_that_the_edit_does_not_change_is_not_credited() -> Result<(), String> {
    const LEAVE: &str = "macro_rules! leave {\n    ($c:expr) => {\n        if $c {\n            return 2;\n        }\n    };\n}\n\n";
    const EDIT: &str = "    if a > 0 && n >= 50 {";
    const IF: &str = "    if a > 0 && n > 50 {\n        1\n    } else {\n        2\n    }\n";
    for (before, after, body, exposed) in [
        // An earlier `return` answers for the boundary input, or does not.
        (
            "    if n < 60 {\n        return 9;\n    }\n",
            "",
            "assert_eq!(f(1, 50), 9);",
            false,
        ),
        (
            "    if n < 40 {\n        return 9;\n    }\n",
            "",
            "assert_eq!(f(1, 50), 2);",
            true,
        ),
        // The same, in a function whose value is not evaluated.
        (
            "    if n < 60 {\n        return side(9);\n    }\n",
            "",
            "assert_eq!(f(1, 50), 9);",
            false,
        ),
        (
            "    if n < 40 {\n        return side(9);\n    }\n",
            "",
            "assert_eq!(f(1, 50), 2);",
            true,
        ),
        // An outer `if` that the input does not enter, or enters.
        (
            "    if n > 70 {\n",
            "    } else {\n        2\n    }\n",
            "assert_eq!(f(1, 50), 2);",
            false,
        ),
        (
            "    if n > 40 {\n",
            "    } else {\n        2\n    }\n",
            "assert_eq!(f(1, 50), 2);",
            true,
        ),
        (
            "    if n > 40 {\n        side(2)\n    } else {\n",
            "    }\n",
            "assert_eq!(f(1, 50), 2);",
            false,
        ),
        // What stands before the condition may leave the function.
        (
            "    leave!(n < 60);\n",
            "",
            "assert_eq!(f(1, 50), 2);",
            false,
        ),
        (
            "    println!(\"{n}\");\n",
            "",
            "assert_eq!(f(1, 50), 2);",
            true,
        ),
        // So may the arguments of a macro that itself returns nothing.
        (
            "    println!(\"{}\", { if n == 50 { return 9; } n });\n",
            "",
            "assert_eq!(f(1, 50), 9);",
            false,
        ),
        (
            "    println!(\"{}\", { leave!(n == 50); n });\n",
            "",
            "assert_eq!(f(1, 50), 2);",
            false,
        ),
        (
            "    assert!(n != 7, \"return {}?\", { let k = n; k });\n",
            "",
            "assert_eq!(f(1, 50), 2);",
            true,
        ),
    ] {
        let lib = format!(
            "{LEAVE}pub fn f(a: i32, n: i32) -> i32 {{\n{before}{IF}{after}}}\n\npub fn side(n: i32) -> i32 {{\n    std::hint::black_box(n)\n}}\n"
        );
        let test = format!("use invisible::f;\n\n#[test]\nfn pinned() {{\n    {body}\n}}\n");
        let line = LEAVE.lines().count() + 2 + before.lines().count();
        let findings = findings_at(&lib, line, EDIT, &test)?;
        let class = findings
            .iter()
            .find(|finding| finding.probe.family == ripr::domain::ProbeFamily::Predicate)
            .map(|finding| finding.class.clone())
            .ok_or_else(|| format!("premise: a predicate finding: {findings:?}"))?;
        assert_eq!(
            class == ExposureClass::Exposed,
            exposed,
            "{before}: {body}: {class:?}"
        );
    }
    // Both branches give 2 at the boundary input, or 2 and 3.
    for (constant, limit) in [("", "50"), ("const LIMIT: i32 = 50;\n", "LIMIT")] {
        for (other, returned, exposed) in [("n - 48", 2, false), ("n - 47", 3, true)] {
            let lib = format!(
                "{constant}pub fn f(a: i32, n: i32) -> i32 {{\n    if a > 9 || n > {limit} {{\n        2\n    }} else {{\n        {other}\n    }}\n}}\n"
            );
            let old = format!("    if a > 9 || n >= {limit} {{");
            let test = format!(
                "use invisible::f;\n\n#[test]\nfn pinned() {{\n    assert_eq!(f(1, 50), {returned});\n}}\n"
            );
            let findings = findings_at(&lib, constant.lines().count() + 2, &old, &test)?;
            assert!(!findings.is_empty(), "premise: {lib}");
            assert_eq!(
                findings
                    .iter()
                    .any(|finding| finding.class == ExposureClass::Exposed),
                exposed,
                "{limit}, {other}: {findings:?}"
            );
        }
    }
    Ok(())
}

/// A call separates the versions only when it runs and names the changed
/// function. A computed part has no literal boundary, so such a call is the
/// one thing that could speak for it.
#[test]
fn only_a_call_of_the_owner_that_runs_separates_the_versions() -> Result<(), String> {
    const TWINS: &str = "struct X;\nimpl X {\n    fn f(a: i32, n: i32) -> i32 { if a > 0 && n * 2 >= 10 { 1 } else { 2 } }\n    fn g(&self) -> i32 { X::f(1, 5) }\n}\nmod other {\n    pub fn f(a: i32, n: i32) -> i32 { if a > 0 && n * 2 >= 10 { 1 } else { 2 } }\n}\n";
    // The call runs, but an assertion in a nested closure is not credited,
    // and neither is a value that two closures hand on.
    let nested_assertion =
        "let g = || assert_eq!(f(1, 5), 2);\n    std::iter::once(()).for_each(|()| g());";
    let through_two =
        "let first = || f(1, 5);\n    let second = || first();\n    assert_eq!(second(), 2);";
    // A closure or a function inside one that runs, runs too. Only the
    // first hands on one bare call, which is credited.
    let inside_another = [
        "let outer = || { let inner = || f(1, 5); inner() };\n    assert_eq!(outer(), 2);",
        "let outer = |a| { let inner = |n| f(a, n); inner(9) + f(1, 5) };\n    assert_eq!(outer(1), 3);",
        "fn check() { let go = || f(1, 5); assert_eq!(go(), 2); }\n    check();",
        "fn outer() -> i32 { fn inner() -> i32 { f(1, 5) } inner() }\n    assert_eq!(outer(), 2);",
    ];
    let mut wrong = Vec::new();
    for (body, separates) in [
        (nested_assertion, true),
        (through_two, true),
        (inside_another[0], true),
        (inside_another[1], true),
        (inside_another[2], true),
        (inside_another[3], true),
        // The outer one never runs, so the inner one does not either.
        (
            "assert_eq!(f(1, 4), 2);\n    let outer = || { let inner = || f(1, 5); inner() };\n    let _ = &outer;",
            false,
        ),
        ("assert_eq!(f(1, 5), 2);", true),
        ("assert_eq!(invisible::f(1, 5), 2);", true),
        ("let g = || f(1, 5);\n    assert_eq!(g(), 2);", true),
        (
            "[(1, 5)].iter().for_each(|(a, n)| assert_eq!(f(*a, *n), 2));",
            true,
        ),
        // Nothing calls the closure, the function or the future.
        (
            "assert_eq!(f(1, 4), 2);\n    let unused = || f(1, 5);",
            false,
        ),
        ("assert_eq!(f(1, 4), 2);\n    let _ = || f(1, 5);", false),
        // Naming the closure does not call it; passing it on may.
        (
            "assert_eq!(f(1, 4), 2);\n    let unused = || f(1, 5);\n    let _ = &unused;",
            false,
        ),
        (
            "assert_eq!(f(1, 4), 2);\n    let unused = || f(1, 5);\n    drop(unused);",
            false,
        ),
        (
            "assert_eq!(f(1, 4), 2);\n    fn unused() { assert_eq!(f(1, 5), 2); }",
            false,
        ),
        (
            "assert_eq!(f(1, 4), 2);\n    let _later = async { f(1, 5) };",
            false,
        ),
        // #22671: the only call stands in code that nothing calls either.
        (
            "assert_eq!(f(1, 4), 2);\n    let first = || f(1, 5);\n    let second = || first();\n    let _ = &second;",
            false,
        ),
        (
            "assert_eq!(f(1, 4), 2);\n    let first = || f(1, 5);\n    let _later = async { first() };",
            false,
        ),
        (
            "assert_eq!(f(1, 4), 2);\n    fn ping(on: bool) -> i32 { if on { pong() } else { f(1, 5) } }\n    fn pong() -> i32 { ping(false) }",
            false,
        ),
        // Another function of the same name.
        (
            "assert_eq!(f(1, 4), 2);\n    assert_eq!(other::f(1, 5), 1);",
            false,
        ),
        (
            "assert_eq!(f(1, 4), 2);\n    assert_eq!(X::f(1, 5), 1);",
            false,
        ),
        (
            "assert_eq!(f(1, 4), 2);\n    assert_eq!(other::f(f(1, 5), 1), 2);",
            false,
        ),
    ] {
        let lib = "pub fn f(a: i32, n: i32) -> i32 {\n    if a > 0 && n * 2 > 10 {\n        1\n    } else {\n        2\n    }\n}\n";
        let test =
            format!("use invisible::f;\n\n{TWINS}\n#[test]\nfn pinned() {{\n    {body}\n}}\n");
        let findings = findings(lib, "    if a > 0 && n * 2 >= 10 {", &test)?;
        assert!(!findings.is_empty(), "premise: {body}");
        let uncredited =
            body == nested_assertion || body == through_two || inside_another[1..].contains(&body);
        let named = findings.iter().any(|finding| {
            finding
                .ripr
                .infect
                .summary
                .contains("give different answers at `f(")
        });
        let exposed = findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed);
        if (named, exposed) != (separates, separates && !uncredited) {
            wrong.push(format!("named {named}, exposed {exposed}: {body}"));
        }
    }
    // An associated function is named through its own type.
    for (call, exposed) in [("S::f(1, 5), 2", true), ("X::f(1, 5), 1", false)] {
        let lib = "pub struct S;\nimpl S {\n    pub fn f(a: i32, n: i32) -> i32 {\n        if a > 0 && n * 2 > 10 { 1 } else { 2 }\n    }\n}\n";
        let test = format!(
            "use invisible::S;\n\n{TWINS}\n#[test]\nfn pinned() {{\n    assert_eq!(S::f(1, 4), 2);\n    assert_eq!({call});\n}}\n"
        );
        let findings = findings_at(
            lib,
            4,
            "        if a > 0 && n * 2 >= 10 { 1 } else { 2 }",
            &test,
        )?;
        assert!(!findings.is_empty(), "premise: {call}");
        assert_eq!(
            findings
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed),
            exposed,
            "{call}: {findings:?}"
        );
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

/// The limit is the constant that the function reads, not one of the same name
/// that another module of its file declares.
#[test]
fn an_imported_limit_is_not_read_from_another_module() -> Result<(), String> {
    for (items, exposed) in [
        ("const LIMIT: i32 = 50;", true),
        (
            "use limits::LIMIT; mod inner { pub const LIMIT: i32 = 50; }",
            false,
        ),
        (
            "use limits::*; mod inner { pub const LIMIT: i32 = 50; }",
            false,
        ),
    ] {
        let lib = format!(
            "mod limits;\n{}\npub fn f(a: i32, n: i32) -> i32 {{\n    if a > 0 && n > LIMIT {{\n        1\n    }} else {{\n        2\n    }}\n}}\n",
            items.replace("; ", ";\n").replace("{ ", "{\n")
        );
        let line = lib.lines().count() - 5;
        let test = "use invisible::f;\n\n#[test]\nfn pinned() {\n    assert_eq!(f(1, 50), 2);\n}\n";
        let findings = findings_with_modules(
            &lib,
            line,
            "    if a > 0 && n >= LIMIT {",
            test,
            &[("src/limits.rs", "pub const LIMIT: i32 = 60;\n")],
        )?;
        assert!(!findings.is_empty(), "premise: {lib}");
        assert_eq!(
            findings
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed),
            exposed,
            "{items}: {findings:?}"
        );
    }
    Ok(())
}

/// The boundary of a computed part is no literal of the test, and a call at
/// which the versions differ is credited all the same.
#[test]
fn a_call_that_separates_a_computed_part_is_credited() -> Result<(), String> {
    for (parameter, first, computed, call, exposed) in [
        ("a: i32", "a == 7", "n * 2 >= 10", "f(7, 5)", true),
        ("a: i32", "a == 7", "n + 1 >= 6", "f(7, 5)", true),
        ("a: char", "a == 'k'", "n * 2 >= 10", "f('k', 5)", true),
        // The other part decides, or the computed value is no boundary.
        ("a: i32", "a == 7", "n * 2 >= 10", "f(6, 5)", false),
        ("a: char", "a == 'k'", "n * 2 >= 10", "f('j', 5)", false),
        ("a: i32", "a == 7", "n * 2 >= 10", "f(7, 4)", false),
    ] {
        let new = computed.replace(">=", ">");
        let lib = format!(
            "pub fn f({parameter}, n: i32) -> i32 {{\n    if {first} && {new} {{\n        1\n    }} else {{\n        2\n    }}\n}}\n"
        );
        let test = format!(
            "use invisible::f;\n\n#[test]\nfn pinned() {{\n    assert_eq!({call}, 2);\n}}\n"
        );
        let findings = findings(&lib, &format!("    if {first} && {computed} {{"), &test)?;
        assert!(!findings.is_empty(), "premise: {lib}");
        assert_eq!(
            findings
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed),
            exposed,
            "{first} && {computed}, {call}: {findings:?}"
        );
    }
    Ok(())
}

/// #21321: a condition over four parameters is compared too.
#[test]
fn a_condition_over_four_parameters_is_read() -> Result<(), String> {
    let lib = "pub fn f(a: i32, b: i32, c: i32, n: i32) -> i32 {\n    if a > b && c > 0 && n > 5 {\n        1\n    } else {\n        2\n    }\n}\n";
    for (body, expected) in [
        ("assert_eq!(f(2, 1, 1, 5), 2);", ExposureClass::Exposed),
        (
            "assert_eq!(f(0, 1, 1, 5), 2);\n    assert_eq!(f(2, 1, 1, 9), 1);",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let test = format!("use invisible::f;\n\n#[test]\nfn pinned() {{\n    {body}\n}}\n");
        let findings = findings(lib, "    if a > b && c > 0 && n >= 5 {", &test)?;
        let class = findings
            .iter()
            .find(|finding| finding.probe.family == ripr::domain::ProbeFamily::Predicate)
            .map(|finding| finding.class.clone())
            .ok_or_else(|| format!("premise: a predicate finding: {findings:?}"))?;
        assert_eq!(class, expected, "{body}");
    }
    Ok(())
}

/// #21321: a limit that a constant names is the boundary, not the literal of
/// the condition that the edit left alone.
#[test]
fn a_named_limit_beside_another_condition_is_the_boundary() -> Result<(), String> {
    let class = |constant: &str, body: &str| -> Result<ExposureClass, String> {
        let lib = format!(
            "{constant}\npub fn f(a: i32, n: i32) -> i32 {{\n    if a > 0 && n > LIMIT {{\n        1\n    }} else {{\n        2\n    }}\n}}\n"
        );
        let test = format!("use invisible::f;\n\n#[test]\nfn pinned() {{\n    {body}\n}}\n");
        let findings = findings_at(&lib, 3, "    if a > 0 && n >= LIMIT {", &test)?;
        findings
            .iter()
            .find(|finding| finding.probe.family == ripr::domain::ProbeFamily::Predicate)
            .map(|finding| finding.class.clone())
            .ok_or_else(|| format!("premise: a predicate finding: {findings:?}"))
    };
    let limit = "pub const LIMIT: i32 = 1_050;";
    for (body, expected) in [
        ("assert_eq!(f(1, 1_050), 2);", ExposureClass::Exposed),
        ("assert_eq!(f(1, 1050), 2);", ExposureClass::Exposed),
        // `0` is the limit of the other condition.
        ("assert_eq!(f(0, 1), 2);", ExposureClass::WeaklyExposed),
        // `a > 0` decides at the boundary.
        (
            "assert_eq!(f(0, 1050), 2);\n    assert_eq!(f(1, 2000), 1);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "for (a, n, want) in [(0, 1050, 2), (1, 9, 2)] {\n        assert_eq!(f(a, n), want);\n    }",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        assert_eq!(class(limit, body)?, expected, "{body}");
    }
    Ok(())
}

/// The class of the predicate finding on `f`, which returns `ty` through
/// `yes` and `no`.
fn typed_boundary((ty, yes, no): (&str, &str, &str), body: &str) -> Result<ExposureClass, String> {
    let lib = format!(
        "pub fn f(a: i32, n: i32) -> {ty} {{\n    if a > 0 && n > 5 {{\n        {yes}\n    }} else {{\n        {no}\n    }}\n}}\n"
    );
    let test = format!("use invisible::f;\n\n#[test]\nfn pinned() {{\n    {body}\n}}\n");
    let findings = findings(&lib, "    if a > 0 && n >= 5 {", &test)?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.family == ripr::domain::ProbeFamily::Predicate)
        .ok_or_else(|| format!("premise: a predicate finding: {findings:?}"))?;
    Ok(finding.class.clone())
}

/// #21311: the changed condition is compared at each call, whatever the owner
/// returns.
#[test]
fn a_boundary_needs_a_separating_input_whatever_the_owner_returns() -> Result<(), String> {
    for (returns, agreeing, separating) in [
        (
            ("&'static str", "\"big\"", "\"small\""),
            "assert_eq!(f(1, 9), \"big\");\n    assert_eq!(f(0, 5), \"small\");",
            "assert_eq!(f(1, 5), \"small\");\n    assert_eq!(f(0, 5), \"small\");",
        ),
        (
            ("Option<i32>", "Some(n)", "None"),
            "assert_eq!(f(1, 9), Some(9));\n    assert_eq!(f(0, 5), None);",
            "for (a, n, want) in [(0, 5, None), (1, 5, None)] {\n        assert_eq!(f(a, n), want);\n    }",
        ),
        (
            ("Result<i32, String>", "Err(\"big\".to_string())", "Ok(n)"),
            "for (a, n, want) in [(0, 5, Ok(5)), (0, 9, Ok(9))] {\n        assert_eq!(f(a, n), want);\n    }",
            "for (a, n, want) in [(0, 5, Ok(5)), (1, 5, Ok(5))] {\n        assert_eq!(f(a, n), want);\n    }",
        ),
    ] {
        assert_eq!(
            typed_boundary(returns, agreeing)?,
            ExposureClass::WeaklyExposed,
            "{agreeing}"
        );
        assert_eq!(
            typed_boundary(returns, separating)?,
            ExposureClass::Exposed,
            "{separating}"
        );
    }
    Ok(())
}

#[test]
fn macro_use_modules_preserve_the_same_value_reading_unless_they_may_rebind() -> Result<(), String>
{
    const LIB: &str = "pub fn scale(x: u32) -> u32 {
    x * 3
}
#[macro_use]
mod macros;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero() {
        assert_eq!(scale(0), 0);
    }
}
";
    let unrelated = [("src/macros.rs", "macro_rules! noop { () => {} }")];
    // The written call feeds zero, but this macro checks one: the edit fails its test.
    let rebound = [(
        "src/macros.rs",
        "macro_rules! assert_eq { ($f:ident($n:literal), $want:expr) => { assert!($f(1) == 2) }; }",
    )];
    let nested = [
        (
            "src/macros.rs",
            "#[path = \"shadow.rs\"]\n#[macro_use]\nmod child;",
        ),
        ("src/shadow.rs", rebound[0].1),
    ];
    // rustc reports an ambiguous macro (E0659) when include! expands this binding.
    let included = [
        ("src/macros.rs", "include!(\"shadow.rs\");"),
        ("src/shadow.rs", rebound[0].1),
    ];
    // #16197: the same E0659 holds for an include ripr cannot read, so in a
    // crate that compiles the test keeps the standard assertion.
    let opaque = [("src/macros.rs", "include!(env!(\"HIDDEN_MACROS\"));")];
    for (shape, modules, class) in [
        ("unrelated", &unrelated[..], ExposureClass::WeaklyExposed),
        ("rebound", &rebound[..], ExposureClass::ReachableUnrevealed),
        (
            "nested rebinding",
            &nested[..],
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "included rebinding",
            &included[..],
            ExposureClass::ReachableUnrevealed,
        ),
        ("opaque include", &opaque[..], ExposureClass::WeaklyExposed),
        ("unresolved", &[][..], ExposureClass::StaticUnknown),
    ] {
        let findings = findings_with_modules(LIB, 2, "    x * 2", "", modules)?;
        let finding = return_value(&findings)?;
        assert_eq!(finding.class, class, "{shape}: {finding:?}");
        assert_eq!(
            reads_same_value(finding),
            matches!(shape, "unrelated" | "opaque include"),
            "{shape}: {finding:?}"
        );
    }
    Ok(())
}

/// #16197: rustc refuses a bare `assert_eq!` a macro expansion would rebind
/// (E0659), so an `include!` ripr cannot read leaves the library's unit tests
/// their credit. The readings that hold a credit back must look past it too:
/// no test here that passes on both versions may read `exposed`, and each
/// test that only the new version passes keeps the class it has without the
/// `include!`.
#[test]
fn an_unread_include_does_not_credit_inputs_where_both_versions_agree() -> Result<(), String> {
    const POINT: &str = "#[derive(Debug, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
pub fn shift(dx: i32) -> Point {
    if dx > 0 {
        Point { x: dx, y: 1 }
    } else {
        Point { x: 0, y: 9 }
    }
}
";
    const MONEY: &str = "#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Money(pub i64);
pub fn fee(a: Money, b: Money) -> Money {
    if a.0 > 100 {
        Money(b.0 - a.0)
    } else {
        Money(0)
    }
}
";
    const PUSH: &str = "pub fn add(v: &mut Vec<u32>, x: u32) {
    if x > 5 {
        v.push(x + 2);
    }
}
";
    // (owner, changed line, its old text, a test both versions pass, a test
    // only the new version passes)
    let owners = [
        (
            "pub fn scale(x: u32) -> u32 {\n    x * 3\n}\n",
            2,
            "    x * 2",
            "assert_eq!(scale(0), 0);",
            "assert_eq!(scale(1), 3);",
        ),
        (
            POINT,
            8,
            "        Point { x: dx, y: 0 }",
            "assert_eq!(shift(-1).y, 9);",
            "assert_eq!(shift(1).y, 1);",
        ),
        (
            MONEY,
            5,
            "        Money(b.0 + a.0)",
            "assert_eq!(fee(Money(2), Money(3)), Money(0));",
            "assert_eq!(fee(Money(102), Money(3)), Money(-99));",
        ),
        (
            PUSH,
            3,
            "        v.push(x + 1);",
            "let mut v = Vec::new();\n        add(&mut v, 1);\n        assert_eq!(v.len(), 0);",
            "let mut v = Vec::new();\n        add(&mut v, 6);\n        assert_eq!(v[0], 8);",
        ),
        (
            "pub fn either(a: u32, b: u32) -> bool {\n    a > 1 || b > 1\n}\n",
            2,
            "    a > 1 && b > 1",
            "assert_eq!(either(0, 0), false);",
            "assert_eq!(either(0, 2), true);",
        ),
    ];
    let hidden = "include!(env!(\"HIDDEN_MACROS\"));";
    let inline = format!("mod macros {{ {hidden} }}\n");
    let declared = "#[macro_use]\nmod macros;\n";
    let module = [("src/macros.rs", hidden)];
    // The literals spell a file name here, so the base side is read another way.
    let spelled = "mod macros { include!(concat!(env!(\"HIDDEN\"), \"/generated.rs\")); }\n";
    for (owner, line, old, agrees, separates) in owners {
        let classes = |prelude: &str, body: &str, modules: &[(&str, &str)]| {
            let lib = format!(
                "{owner}{prelude}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
            );
            findings_with_modules(&lib, line, old, "", modules).map(|findings| {
                findings
                    .into_iter()
                    .map(|finding| (finding.probe.family.as_str(), finding.class))
                    .collect::<Vec<_>>()
            })
        };
        let plain = classes("", separates, &[])?;
        // The predicate probe of a returned `||` is not credited either way.
        assert!(
            plain
                .iter()
                .any(|(_, class)| *class == ExposureClass::Exposed),
            "{separates}: {plain:?}"
        );
        for (prelude, modules) in [
            (inline.as_str(), &[][..]),
            (spelled, &[][..]),
            (declared, &module[..]),
        ] {
            assert_eq!(classes(prelude, separates, modules)?, plain, "{separates}");
            let agreeing = classes(prelude, agrees, modules)?;
            assert!(
                !agreeing.is_empty()
                    && agreeing
                        .iter()
                        .all(|(_, class)| *class != ExposureClass::Exposed),
                "{agrees}: {prelude}: {agreeing:?}"
            );
        }
    }
    Ok(())
}

/// #16197: the whole-repository seam view credits through the same pin, so its
/// unentered-guard reading looks past the same `include!`.
#[test]
fn the_seam_view_does_not_credit_a_missed_guard_beside_an_unread_include() -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let push_grips = |include: &str, input: u32, length: usize| {
        let repo = TempRepo {
            root: std::env::temp_dir().join(format!(
                "ripr-invisible-seam-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
        };
        let write = |path: &str, text: &str| {
            std::fs::write(repo.root.join(path), text)
                .map_err(|error| format!("write {path}: {error}"))
        };
        std::fs::create_dir_all(repo.root.join("src"))
            .map_err(|error| format!("src dir: {error}"))?;
        write(
            "Cargo.toml",
            "[package]\nname = \"invisible\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write(
            "src/lib.rs",
            &format!(
                "pub fn add(v: &mut Vec<u32>, x: u32) {{\n    if x > 5 {{\n        v.push(x + 2);\n    }}\n}}\n{include}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        let mut v = Vec::new();\n        add(&mut v, {input});\n        assert_eq!(v.len(), {length});\n    }}\n}}\n"
            ),
        )?;
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root", ".", "--format", "repo-exposure-json"])
            .current_dir(&repo.root)
            .output()
            .map_err(|error| format!("run ripr: {error}"))?;
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("parse report: {error}: {output:?}"))?;
        let grips: Vec<String> = report["seams"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|seam| seam["expression"] == "v.push(x + 2)")
            .filter_map(|seam| seam["grip_class"].as_str().map(str::to_string))
            .collect();
        if grips.is_empty() {
            return Err(format!("no push seam: {report}"));
        }
        Ok(grips)
    };
    let include = "mod macros { include!(env!(\"HIDDEN_MACROS\")); }\n";
    let skipped = push_grips("", 1, 0)?;
    assert!(
        skipped.iter().all(|grip| grip == "activation_unknown"),
        "{skipped:?}"
    );
    assert_eq!(push_grips(include, 1, 0)?, skipped);
    assert_eq!(push_grips(include, 9, 1)?, push_grips("", 9, 1)?);
    Ok(())
}

#[test]
fn resolving_macro_use_for_invisibility_does_not_grant_truth_table_credit() -> Result<(), String> {
    let lib = "pub fn can_ship(paid: bool, in_stock: bool) -> bool {
    in_stock && paid
}
#[macro_use]
mod macros;
";
    let test = "use invisible::can_ship;
#[test]
fn rows() {
    assert_eq!(can_ship(true, true), true);
    assert_eq!(can_ship(true, false), false);
    assert_eq!(can_ship(false, true), false);
}
";
    let findings = findings_with_modules(
        lib,
        2,
        "    paid && in_stock",
        test,
        &[("src/macros.rs", "macro_rules! noop { () => {} }")],
    )?;
    assert_eq!(
        of_family(&findings, "predicate")?.ripr.infect.state,
        ripr::domain::StageState::Unknown
    );
    assert_eq!(
        return_value(&findings)?.class,
        ExposureClass::PropagationUnknown
    );
    Ok(())
}

#[test]
fn an_input_where_pow_bases_agree_does_not_expose_the_change() -> Result<(), String> {
    // `3^0 == 2^0`: the only asserted input cannot tell the versions apart.
    let findings = findings(
        POW,
        POW_OLD,
        "use invisible::backoff_ms;\n\n#[test]\nfn first() {\n    assert_eq!(backoff_ms(0, 100), 100);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn an_input_below_the_cap_does_not_expose_a_raised_cap() -> Result<(), String> {
    let findings = findings(
        MIN,
        MIN_OLD,
        "use invisible::capped;\n\n#[test]\nfn low() {\n    assert_eq!(capped(3), 3);\n}\n",
    )?;
    assert_ne!(return_value(&findings)?.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_second_input_that_separates_the_versions_keeps_the_credit() -> Result<(), String> {
    // Control: `backoff_ms(1, 100)` is 300 changed and 200 before.
    let findings = findings(
        POW,
        POW_OLD,
        "use invisible::backoff_ms;\n\n#[test]\nfn first() {\n    assert_eq!(backoff_ms(0, 100), 100);\n}\n\n#[test]\nfn second() {\n    assert_eq!(backoff_ms(1, 100), 300);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(
        !finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn an_input_that_hits_the_cap_keeps_the_credit() -> Result<(), String> {
    // Control: `capped(9)` is 6 changed and 5 before.
    let findings = findings(
        MIN,
        MIN_OLD,
        "use invisible::capped;\n\n#[test]\nfn high() {\n    assert_eq!(capped(9), 6);\n}\n",
    )?;
    assert!(
        !return_value(&findings)?
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value")
    );
    Ok(())
}

#[test]
fn an_owner_call_in_the_expected_operand_keeps_the_credit() -> Result<(), String> {
    // Control: `capped(3)` agrees, but `capped(9) - 3` is 3 changed and 2 before.
    let findings = findings(
        MIN,
        MIN_OLD,
        "use invisible::capped;\n\n#[test]\nfn wide() {\n    assert_eq!(capped(3), capped(9) - 3);\n}\n",
    )?;
    assert!(
        !return_value(&findings)?
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value")
    );
    Ok(())
}

#[test]
fn a_computed_argument_keeps_the_credit() -> Result<(), String> {
    // Control: `next()` is not a literal, so nothing is folded or claimed.
    let findings = findings(
        MIN,
        MIN_OLD,
        "use invisible::capped;\n\nfn next() -> u32 {\n    3\n}\n\n#[test]\nfn computed() {\n    assert_eq!(capped(next()), 3);\n}\n",
    )?;
    assert!(
        !return_value(&findings)?
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value")
    );
    Ok(())
}

#[test]
fn a_relational_sibling_that_holds_on_both_versions_does_not_expose_the_change()
-> Result<(), String> {
    // `backoff_ms(3, 100) > backoff_ms(1, 100)` is true before (800 > 200) and after (2700 > 300).
    let findings = findings(
        POW,
        POW_OLD,
        "use invisible::backoff_ms;\n\n#[test]\nfn first() {\n    assert_eq!(backoff_ms(0, 100), 100);\n}\n\n#[test]\nfn grows() {\n    assert!(backoff_ms(3, 100) > backoff_ms(1, 100));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The asserted inputs do evaluate differently (800 vs 2700), so the
    // summary names the unchanged comparison truth, not a missing input
    // difference (#10916).
    assert!(
        finding.ripr.infect.summary.contains("same truth value"),
        "{finding:?}"
    );
    assert!(
        !finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn a_rebound_assert_macro_keeps_the_credit() -> Result<(), String> {
    // Control: the written relational tokens fold the same on both versions,
    // but the file rebinds `assert!` to an exact-value check the baseline
    // fails (`2700` after vs `800` before). Ripr reads macro names, not
    // expansions, so both invisible readings must decline and today's
    // non-relational reading keeps the finding (#10920 review).
    let test = "use invisible::backoff_ms;\n\nmacro_rules! assert {\n    ($f:ident($($a:tt)*) > $g:ident($($b:tt)*)) => {\n        std::assert_eq!($f($($a)*), 2700)\n    };\n}\n\n#[test]\nfn first() {\n    assert_eq!(backoff_ms(0, 100), 100);\n}\n\n#[test]\nfn grows() {\n    assert!(backoff_ms(3, 100) > backoff_ms(1, 100));\n}\n";
    let findings = findings(POW, POW_OLD, test)?;
    let finding = return_value(&findings)?;
    assert!(
        !finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    assert!(
        !finding.ripr.infect.summary.contains("same truth value"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn a_relational_assertion_that_flips_between_versions_keeps_the_credit() -> Result<(), String> {
    // Control: `backoff_ms(3, 100) > 1000` is true after (2700) and false before (800).
    let findings = findings(
        POW,
        POW_OLD,
        "use invisible::backoff_ms;\n\n#[test]\nfn first() {\n    assert_eq!(backoff_ms(0, 100), 100);\n}\n\n#[test]\nfn big() {\n    assert!(backoff_ms(3, 100) > 1000);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(
        !finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    // The flip is a discriminator for the relational reading too, so the
    // truth-value summary must not appear either (#10920 review).
    assert!(
        !finding.ripr.infect.summary.contains("same truth value"),
        "{finding:?}"
    );
    Ok(())
}

const LITERAL: &str = "impl Builder {\n    pub fn build(self) -> Req { Req { url: self.url, timeout_ms: self.timeout_ms.unwrap_or(3_000) } }\n\n    pub fn new(url: &str) -> Self { Builder { url: url.to_string(), timeout_ms: None } }\n\n    pub fn timeout_ms(mut self, t: u64) -> Self { self.timeout_ms = Some(t); self }\n}\n\npub struct Builder { url: String, timeout_ms: Option<u64> }\n\n#[derive(Debug)]\npub struct Req { pub url: String, pub timeout_ms: u64 }\n";
const LITERAL_OLD: &str = "    pub fn build(self) -> Req { Req { url: self.url, timeout_ms: self.timeout_ms.unwrap_or(30_000) } }";

#[test]
fn an_assertion_on_an_untouched_field_does_not_expose_a_changed_default() -> Result<(), String> {
    // #10916 case 2: only `timeout_ms` moved. The test reads `url`, and reads
    // `timeout_ms` only after setting it, so nothing the diff changed reaches
    // an assertion.
    let findings = findings(
        LITERAL,
        LITERAL_OLD,
        "use invisible::Builder;\n\n#[test]\nfn url_kept() {\n    assert_eq!(Builder::new(\"http://x\").build().url, \"http://x\");\n}\n\n#[test]\nfn explicit() {\n    let r = Builder::new(\"u\").timeout_ms(500).build();\n    assert_eq!(r.timeout_ms, 500);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_assertion_that_reads_the_changed_default_keeps_the_credit() -> Result<(), String> {
    // Control: the default is read and pinned to the new value.
    let findings = findings(
        LITERAL,
        LITERAL_OLD,
        "use invisible::Builder;\n\n#[test]\nfn url_kept() {\n    assert_eq!(Builder::new(\"http://x\").build().url, \"http://x\");\n}\n\n#[test]\nfn default() {\n    assert_eq!(Builder::new(\"u\").build().timeout_ms, 3_000);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_path_qualified_call_at_an_agreeing_input_does_not_expose_the_change() -> Result<(), String> {
    // #15414: `invisible::capped(3)` is the same call as `capped(3)`; both
    // versions return 3, so the qualified spelling must not earn credit.
    let findings = findings(
        MIN,
        MIN_OLD,
        "#[test]\nfn low() {\n    assert_eq!(invisible::capped(3), 3);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn a_crate_rooted_qualified_call_at_an_agreeing_input_does_not_expose_the_change()
-> Result<(), String> {
    let findings = findings(
        POW,
        POW_OLD,
        "#[test]\nfn first() {\n    assert_eq!(::invisible::backoff_ms(0, 100), 100);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn a_path_qualified_call_at_a_separating_input_keeps_the_credit() -> Result<(), String> {
    // Control: `invisible::capped(9)` is 6 changed and 5 before.
    let findings = findings(
        MIN,
        MIN_OLD,
        "#[test]\nfn high() {\n    assert_eq!(invisible::capped(9), 6);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(
        !finding
            .ripr
            .infect
            .summary
            .contains("evaluate to the same value"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn a_method_call_through_a_path_is_not_read_as_the_owner() -> Result<(), String> {
    // Control: `invisible::other().capped(3)` is not a plain path to the
    // owner, so the qualified reading declines and nothing is claimed.
    let lib = "pub fn capped(attempt: u32) -> u32 {\n    attempt.min(6)\n}\n\npub struct S;\npub fn other() -> S { S }\nimpl S { pub fn capped(&self, a: u32) -> u32 { a + 100 } }\n";
    let findings = findings(
        lib,
        MIN_OLD,
        "#[test]\nfn low() {\n    assert_eq!(invisible::other().capped(3), 103);\n}\n",
    )?;
    assert!(!findings.is_empty(), "the changed owner should be analyzed");
    for finding in &findings {
        assert!(
            !finding
                .ripr
                .infect
                .summary
                .contains("evaluate to the same value"),
            "{finding:?}"
        );
    }
    Ok(())
}

// #15272: inputs that cannot discriminate (a zero receiver field, equal
// arguments, a tuple both versions build alike) must not read `exposed`.

const DOUBLE: &str = "pub struct Acc {\n    pub base: u64,\n}\n\nimpl Acc {\n    pub fn double(&self) -> u64 {\n        self.base * 3\n    }\n}\n";
const DOUBLE_LINE: usize = 7;
const DOUBLE_OLD: &str = "        self.base * 2";
const DOUBLE_ONE_LINE: &str = "impl Acc {\n    pub fn double(&self) -> u64 { self.base * 3 }\n}\n\npub struct Acc { pub base: u64 }\n";
const DOUBLE_ONE_LINE_OLD: &str = "    pub fn double(&self) -> u64 { self.base * 2 }";

fn double_test(body: &str) -> String {
    format!("use invisible::Acc;\n\n#[test]\nfn pinned() {{\n{body}\n}}\n")
}

#[test]
fn a_zero_receiver_field_does_not_expose_a_changed_multiplier() -> Result<(), String> {
    // `0 * 3 == 0 * 2`: the literal receiver cannot tell the versions apart.
    let findings = findings_at(
        DOUBLE,
        DOUBLE_LINE,
        DOUBLE_OLD,
        &double_test("    assert_eq!(Acc { base: 0 }.double(), 0);"),
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_zero_receiver_field_does_not_expose_a_one_line_method() -> Result<(), String> {
    let findings = findings(
        DOUBLE_ONE_LINE,
        DOUBLE_ONE_LINE_OLD,
        &double_test("    assert_eq!(Acc { base: 0 }.double(), 0);"),
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_nonzero_receiver_field_keeps_the_credit() -> Result<(), String> {
    // Control: `2 * 3` is 6 changed and 4 before, on both method layouts.
    let test = double_test("    assert_eq!(Acc { base: 2 }.double(), 6);");
    for findings in [
        findings_at(DOUBLE, DOUBLE_LINE, DOUBLE_OLD, &test)?,
        findings(DOUBLE_ONE_LINE, DOUBLE_ONE_LINE_OLD, &test)?,
    ] {
        let finding = return_value(&findings)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
        assert!(!reads_same_value(finding), "{finding:?}");
    }
    Ok(())
}

#[test]
fn a_receiver_the_assertion_does_not_spell_keeps_the_credit() -> Result<(), String> {
    // Controls: the receiver's fields are read only from a record literal of
    // the owner's self type. A changing binding, a constructor, a functional
    // update and a field shorthand each hold a value the assertion does not show.
    for body in [
        "    let mut acc = Acc { base: 0 };\n    acc.base = 0;\n    assert_eq!(acc.double(), 0);",
        "    assert_eq!(zero().double(), 0);\n}\n\nfn zero() -> Acc {\n    Acc { base: 0 }",
        "    assert_eq!(Acc { ..Acc { base: 0 } }.double(), 0);",
        "    let base = 0;\n    assert_eq!(Acc { base }.double(), 0);",
    ] {
        for findings in [
            findings_at(DOUBLE, DOUBLE_LINE, DOUBLE_OLD, &double_test(body))?,
            findings(DOUBLE_ONE_LINE, DOUBLE_ONE_LINE_OLD, &double_test(body))?,
        ] {
            let finding = return_value(&findings)?;
            assert!(!reads_same_value(finding), "{body}: {finding:?}");
        }
    }
    Ok(())
}

/// #22396: a plain `let` holds the value it was given, so `0 * 2` and `0 * 3`
/// are the same through it too. At `1` they differ.
#[test]
fn a_receiver_held_in_a_plain_let_reads_as_the_literal() -> Result<(), String> {
    for (base, same) in [(0, true), (1, false)] {
        let body = format!(
            "    let acc = Acc {{ base: {base} }};\n    assert_eq!(acc.double(), {});",
            base * 3
        );
        let findings = findings_at(DOUBLE, DOUBLE_LINE, DOUBLE_OLD, &double_test(&body))?;
        let finding = return_value(&findings)?;
        assert_eq!(reads_same_value(finding), same, "{body}: {finding:?}");
    }
    for (held, value, same) in [(2, 4, true), (5, 7, false)] {
        let body = format!("    let u = Unicode({held});\n    assert_eq!(u.doubled(), {value});");
        let findings = findings_at(
            TUPLE_DOUBLE,
            TUPLE_DOUBLE_LINE,
            TUPLE_DOUBLE_OLD,
            &tuple_double_test(&body),
        )?;
        let finding = return_value(&findings)?;
        assert_eq!(reads_same_value(finding), same, "{body}: {finding:?}");
    }
    Ok(())
}

#[test]
fn a_record_literal_of_another_type_is_not_read_as_the_receiver() -> Result<(), String> {
    // Control: `Twin { base: 0 }.double()` calls another method. Reading it
    // against `Acc::double` would claim an input the owner never saw.
    let lib = "pub struct Acc {\n    pub base: u64,\n}\n\nimpl Acc {\n    pub fn double(&self) -> u64 {\n        self.base * 3\n    }\n}\n\npub struct Twin {\n    pub base: u64,\n}\n\nimpl Twin {\n    pub fn double(&self) -> u64 {\n        self.base + 7\n    }\n}\n";
    let findings = findings_at(
        lib,
        DOUBLE_LINE,
        DOUBLE_OLD,
        "use invisible::Twin;\n\n#[test]\nfn twin() {\n    assert_eq!(Twin { base: 0 }.double(), 7);\n}\n",
    )?;
    for finding in &findings {
        assert!(!reads_same_value(finding), "{finding:?}");
    }
    Ok(())
}

// #20204: a path-qualified owner call reads like the imported one.

const CUT: &str = "pub fn cut(price: u32) -> u32 {\n    if price >= 100 { 1 } else { 2 }\n}\n\npub fn tail() {}\n";
const AT_100: &str = "#[test]\nfn at_100() {\n    assert_eq!(cut(100), 1);\n}\n";
const AT_5: &str = "#[test]\nfn at_5() {\n    assert_eq!(cut(5), 2);\n}\n";

/// The predicate finding under `test`, whose calls spell the owner by its
/// path or, when `imported`, through a `use`.
fn cut_predicate(old: &str, test: &str, imported: bool) -> Result<Finding, String> {
    let test = if imported {
        format!("use invisible::cut;\n\n{test}")
    } else {
        test.replace("cut(", "invisible::cut(")
    };
    of_family(&findings(CUT, old, &test)?, "predicate").cloned()
}

#[test]
fn a_path_qualified_call_at_which_both_versions_agree_is_not_a_discriminator() -> Result<(), String>
{
    // Each old condition is already true at 100 and differs elsewhere.
    for old in ["true", "price < 200", "price % 2 == 0"] {
        let old = format!("    if {old} {{ 1 }} else {{ 2 }}");
        for imported in [true, false] {
            let finding = cut_predicate(&old, AT_100, imported)?;
            assert_eq!(
                finding.class,
                ExposureClass::WeaklyExposed,
                "{old}, imported {imported}: {finding:?}"
            );
            assert!(reads_same_value(&finding), "{old}: {finding:?}");
        }
    }
    Ok(())
}

#[test]
fn a_path_qualified_call_that_separates_the_versions_keeps_the_credit() -> Result<(), String> {
    // Controls: `>` and `>=` differ at 100, and a second test at 5 fails on
    // the old always-true condition.
    let operator = "    if price > 100 { 1 } else { 2 }";
    let forced = "    if true { 1 } else { 2 }";
    for (old, test) in [
        (operator, AT_100.to_string()),
        (forced, format!("{AT_100}\n{AT_5}")),
    ] {
        for imported in [true, false] {
            let finding = cut_predicate(old, &test, imported)?;
            assert_eq!(
                finding.class,
                ExposureClass::Exposed,
                "{old}, imported {imported}: {finding:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_path_qualified_returned_comparison_reads_the_agreeing_input() -> Result<(), String> {
    let lib = "pub fn cut(price: u32) -> bool {\n    price >= 100\n}\n\npub fn tail() {}\n";
    let test = "#[test]\nfn at_100() {\n    assert!(invisible::cut(100));\n}\n";
    for (old, class) in [
        ("    price > 50", ExposureClass::WeaklyExposed),
        ("    price > 100", ExposureClass::Exposed),
        // No input separates an equivalent rewrite, so its reading stays.
        ("    100 <= price", ExposureClass::Exposed),
    ] {
        let findings = findings(lib, old, test)?;
        let finding = return_value(&findings)?;
        assert_eq!(finding.class, class, "{old}: {finding:?}");
    }
    Ok(())
}

// #19009: a tuple field read (`self.0`) on a tuple-struct literal receiver.

const TUPLE_DOUBLE: &str = "pub struct Unicode(pub u32);\n\nimpl Unicode {\n    pub fn doubled(&self) -> u32 {\n        self.0 + 2\n    }\n}\n";
const TUPLE_DOUBLE_LINE: usize = 5;
const TUPLE_DOUBLE_OLD: &str = "        self.0 * 2";

fn tuple_double_test(body: &str) -> String {
    format!("use invisible::Unicode;\n\n#[test]\nfn pinned() {{\n{body}\n}}\n")
}

#[test]
fn a_tuple_receiver_at_which_both_operators_agree_does_not_expose_the_swap() -> Result<(), String> {
    // `2 * 2 == 2 + 2`: the one asserted receiver cannot tell `*` from `+`.
    for body in [
        "    assert_eq!(Unicode(2).doubled(), 4);",
        "    assert_eq!((Unicode(1 + 1)).doubled(), 4);",
    ] {
        let findings = findings_at(
            TUPLE_DOUBLE,
            TUPLE_DOUBLE_LINE,
            TUPLE_DOUBLE_OLD,
            &tuple_double_test(body),
        )?;
        let finding = return_value(&findings)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
        assert!(reads_same_value(finding), "{body}: {finding:?}");
    }
    Ok(())
}

#[test]
fn a_tuple_receiver_at_which_the_operators_differ_keeps_the_credit() -> Result<(), String> {
    // Control: `5 * 2` is 10 before and `5 + 2` is 7 changed.
    let findings = findings_at(
        TUPLE_DOUBLE,
        TUPLE_DOUBLE_LINE,
        TUPLE_DOUBLE_OLD,
        &tuple_double_test("    assert_eq!(Unicode(5).doubled(), 7);"),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(!reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_tuple_receiver_the_assertion_does_not_spell_keeps_its_reading() -> Result<(), String> {
    // Controls: a changing binding, a constructor fn and a named field value
    // each hold a receiver value the assertion does not show.
    for body in [
        "    let mut u = Unicode(3);\n    u.0 = 2;\n    assert_eq!(u.doubled(), 4);",
        "    assert_eq!(two().doubled(), 4);\n}\n\nfn two() -> Unicode {\n    Unicode(2)",
        "    let n = 2;\n    assert_eq!(Unicode(n).doubled(), 4);",
    ] {
        let findings = findings_at(
            TUPLE_DOUBLE,
            TUPLE_DOUBLE_LINE,
            TUPLE_DOUBLE_OLD,
            &tuple_double_test(body),
        )?;
        let finding = return_value(&findings)?;
        assert!(!reads_same_value(finding), "{body}: {finding:?}");
    }
    Ok(())
}

// #18865: a receiver built by the self type's own constructor fn.

const BUILT: &str = "pub struct ByteSize(pub u64);\n\nimpl ByteSize {\n    pub fn b(n: u64) -> ByteSize {\n        let n = n + 1;\n        ByteSize(n)\n    }\n\n    pub fn is_zero(&self) -> bool {\n        self.0 == 2\n    }\n}\n";
const BUILT_LINE: usize = 10;
const BUILT_OLD: &str = "        self.0 == 0";

fn built_test(body: &str) -> String {
    format!("use invisible::ByteSize;\n\n#[test]\nfn pinned() {{\n{body}\n}}\n")
}

#[test]
fn a_constructed_receiver_at_which_both_predicates_agree_does_not_expose_the_edit()
-> Result<(), String> {
    // `b(0)` stores 1: `1 == 0` and `1 == 2` are both false. `b(4)` stores 5.
    for body in [
        "    assert_eq!(ByteSize::b(0).is_zero(), false);",
        "    assert!(!ByteSize::b(4).is_zero());",
    ] {
        let findings = findings_at(BUILT, BUILT_LINE, BUILT_OLD, &built_test(body))?;
        let finding = return_value(&findings)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
        assert!(reads_same_value(finding), "{body}: {finding:?}");
    }
    Ok(())
}

#[test]
fn a_constructed_receiver_at_which_the_predicates_differ_is_not_read_as_agreeing()
-> Result<(), String> {
    // Control: `b(1)` stores 2, where the changed owner is true and the
    // baseline false. The class is another gate's (#16114 withholds a
    // returned comparison pinned away from its boundary); this reading must
    // not claim the versions agree.
    let findings = findings_at(
        BUILT,
        BUILT_LINE,
        BUILT_OLD,
        &built_test("    assert_eq!(ByteSize::b(1).is_zero(), true);"),
    )?;
    let finding = return_value(&findings)?;
    assert!(!reads_same_value(finding), "{finding:?}");
    Ok(())
}

const BUILT_PART: &str = "pub struct ByteSize(pub u64);\n\nimpl ByteSize {\n    pub fn b(n: u64) -> ByteSize {\n        let n = n + 1;\n        ByteSize(n)\n    }\n\n    pub fn part(&self) -> u64 {\n        self.0 / 4\n    }\n}\n";
const BUILT_PART_OLD: &str = "        self.0 / 2";

#[test]
fn a_constructed_receiver_at_which_both_quotients_agree_does_not_expose_the_edit()
-> Result<(), String> {
    // `b(0)` stores 1: `1 / 2` and `1 / 4` are both 0.
    let findings = findings_at(
        BUILT_PART,
        BUILT_LINE,
        BUILT_PART_OLD,
        &built_test("    assert_eq!(ByteSize::b(0).part(), 0);"),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_constructed_receiver_at_which_the_quotients_differ_keeps_the_credit() -> Result<(), String> {
    // Control: `b(3)` stores 4: `4 / 2` is 2 before and `4 / 4` is 1 changed.
    let findings = findings_at(
        BUILT_PART,
        BUILT_LINE,
        BUILT_PART_OLD,
        &built_test("    assert_eq!(ByteSize::b(3).part(), 1);"),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(!reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_constructor_the_reading_does_not_follow_keeps_its_reading() -> Result<(), String> {
    // Controls: the stored value comes through a helper, a rebound binding or
    // an early return, or the type is declared a second time in the file.
    let body = built_test("    assert_eq!(ByteSize::b(0).is_zero(), false);");
    for (name, lib) in [
        (
            "helper",
            BUILT.replace("let n = n + 1;", "let n = shift(n);")
                + "\nfn shift(n: u64) -> u64 {\n    n + 1\n}\n",
        ),
        (
            "rebound",
            BUILT.replace("let n = n + 1;", "let mut n = n; n += 1;"),
        ),
        (
            "early return",
            BUILT.replace(
                "let n = n + 1;",
                "if n > 9 { return ByteSize(0); } let n = n + 1;",
            ),
        ),
        (
            "second declaration",
            BUILT.to_string()
                + "\npub mod other {\n    pub enum ByteSize {\n        Zero,\n    }\n}\n",
        ),
    ] {
        let findings = findings_at(&lib, BUILT_LINE, BUILT_OLD, &body)?;
        let finding = return_value(&findings)?;
        assert!(!reads_same_value(finding), "{name}: {finding:?}");
    }
    Ok(())
}

const LARGEST: &str = "pub fn largest<T: PartialOrd>(a: T, b: T) -> T {\n    if a > b { b } else { a }\n}\n\npub fn tail() {}\n";
const LARGEST_OLD: &str = "    if a > b { a } else { b }";

#[test]
fn equal_arguments_do_not_expose_swapped_arms() -> Result<(), String> {
    // `largest(2, 2)` returns 2 from either arm on either version, though
    // the inputs sit exactly on the `a > b` boundary.
    let findings = findings(
        LARGEST,
        LARGEST_OLD,
        "use invisible::largest;\n\n#[test]\nfn equal() {\n    assert_eq!(largest(2, 2), 2);\n}\n",
    )?;
    assert!(!findings.is_empty(), "the changed owner should be analyzed");
    for finding in &findings {
        assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
        assert!(reads_same_value(finding), "{finding:?}");
    }
    Ok(())
}

#[test]
fn unequal_arguments_are_not_read_as_agreeing() -> Result<(), String> {
    // Control: `largest(1, 2)` is 1 changed and 2 before.
    let findings = findings(
        LARGEST,
        LARGEST_OLD,
        "use invisible::largest;\n\n#[test]\nfn equal() {\n    assert_eq!(largest(2, 2), 2);\n}\n\n#[test]\nfn unequal() {\n    assert_eq!(largest(1, 2), 1);\n}\n",
    )?;
    assert!(!findings.is_empty(), "the changed owner should be analyzed");
    for finding in &findings {
        assert!(!reads_same_value(finding), "{finding:?}");
    }
    Ok(())
}

#[test]
fn an_owner_another_function_calls_is_not_read_as_agreeing() -> Result<(), String> {
    // Control: `widest` may feed `largest` inputs no test names.
    let lib = "pub fn largest<T: PartialOrd>(a: T, b: T) -> T {\n    if a > b { b } else { a }\n}\n\npub fn widest(a: u32, b: u32) -> u32 {\n    largest(a + 1, b)\n}\n";
    let findings = findings(
        lib,
        LARGEST_OLD,
        "use invisible::{largest, widest};\n\n#[test]\nfn equal() {\n    assert_eq!(largest(2, 2), 2);\n}\n\n#[test]\nfn wide() {\n    assert_eq!(widest(1, 2), 2);\n}\n",
    )?;
    assert!(!findings.is_empty(), "the changed owner should be analyzed");
    for finding in &findings {
        assert!(!reads_same_value(finding), "{finding:?}");
    }
    Ok(())
}

/// #21945: a method whose name matches a callee in its changed return must not
/// read `exposed` from an assertion that only spells the owner as `.name(`.
const PAIR_LIB: &str = "pub struct Pair {
    left: Vec<u32>,
    right: Vec<u32>,
}

impl Pair {
    pub fn with(left: Vec<u32>, right: Vec<u32>) -> Self {
        Self { left, right }
    }

    pub fn capacity(&self) -> usize {
        self.left.capacity().min(self.right.capacity())
    }

    pub fn extent(&self) -> usize {
        self.left.capacity().min(self.right.capacity())
    }
}
";

fn pair_capacity_finding(body: &str, old: &str) -> Result<Finding, String> {
    let items = findings_at(
        PAIR_LIB,
        12,
        old,
        &format!("use invisible::Pair;\n\n#[test]\nfn t() {{\n    {body}\n}}\n"),
    )?;
    Ok(return_value(&items)?.clone())
}

#[test]
fn a_method_named_like_its_fields_method_reads_agreeing_input_weakly_exposed() -> Result<(), String>
{
    const OLD: &str = "        self.left.capacity().max(self.right.capacity())";
    let body = "assert_eq!(Pair::with(Vec::new(), Vec::new()).capacity(), 0);";
    let finding = pair_capacity_finding(body, OLD)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(
        finding.related_tests[0].miss,
        Some(ripr::domain::RelatedTestMiss::ObservationUnconfirmed)
    );
    Ok(())
}

#[test]
fn a_method_named_like_its_fields_method_keeps_exposed_when_input_separates() -> Result<(), String>
{
    const OLD: &str = "        self.left.capacity().max(self.right.capacity())";
    let body = "let left = Vec::from([0u32, 0]);\n    let right = Vec::from([0u32, 0, 0, 0, 0]);\n    assert_eq!(Pair::with(left, right).capacity(), 2);";
    let finding = pair_capacity_finding(body, OLD)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_local_named_like_the_method_on_an_untaken_branch_reads_weakly_exposed() -> Result<(), String> {
    const LIB: &str = "pub struct Net(Vec<u8>);

impl Net {
    pub fn empty() -> Self {
        Self(Vec::new())
    }

    pub fn count(&self) -> usize {
        if self.0.is_empty() {
            0
        } else {
            let count = 0;
            count + self.0.iter().count()
        }
    }
}
";
    const OLD: &str = "            count + self.0.iter().skip(1).count()";
    let items = findings_at(
        LIB,
        13,
        OLD,
        "use invisible::Net;

#[test]
fn empty_count() {
    assert_eq!(Net::empty().count(), 0);
}
",
    )?;
    let finding = return_value(&items)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(
        finding.related_tests[0].miss,
        Some(ripr::domain::RelatedTestMiss::ObservationUnconfirmed)
    );
    Ok(())
}

#[test]
fn a_rebound_assert_eq_is_not_read_as_agreeing() -> Result<(), String> {
    // Control: the file rebinds `assert_eq!`, so its written operands are
    // not what runs.
    let test = "use invisible::largest;\n\nmacro_rules! assert_eq {\n    ($f:ident($a:expr, $b:expr), $e:expr) => {\n        std::assert_eq!($f($a - 1, $b), 1)\n    };\n}\n\n#[test]\nfn equal() {\n    assert_eq!(largest(2, 2), 2);\n}\n";
    let findings = findings(LARGEST, LARGEST_OLD, test)?;
    assert!(!findings.is_empty(), "the changed owner should be analyzed");
    for finding in &findings {
        assert!(!reads_same_value(finding), "{finding:?}");
    }
    Ok(())
}

const PAIR: &str = "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0)\n}\n\npub fn tail() {}\n";
const PAIR_OLD: &str = "    (a, a > 0)";

#[test]
fn a_tuple_both_versions_build_alike_does_not_expose_a_changed_component() -> Result<(), String> {
    // `pair(5)` is `(5, true)` under `a > 0` and under `a >= 0`.
    let findings = findings(
        PAIR,
        PAIR_OLD,
        "use invisible::pair;\n\n#[test]\nfn five() {\n    assert_eq!(pair(5), (5, true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    // The predicate lens has its own reading of the same line; it must not
    // credit the input either.
    let predicate = of_family(&findings, "predicate")?;
    assert_ne!(predicate.class, ExposureClass::Exposed, "{predicate:?}");
    Ok(())
}

#[test]
fn a_tuple_the_versions_build_differently_keeps_the_credit() -> Result<(), String> {
    // Control: `pair(0)` is `(0, true)` changed and `(0, false)` before.
    let findings = findings(
        PAIR,
        PAIR_OLD,
        "use invisible::pair;\n\n#[test]\nfn five() {\n    assert_eq!(pair(5), (5, true));\n}\n\n#[test]\nfn zero() {\n    assert_eq!(pair(0), (0, true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(!reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_tuple_tail_predicate_reaches_the_returned_tuple() -> Result<(), String> {
    // #16006 item 1: the bool component reaches the returned tuple the test
    // compares, so propagation must not stay unknown once a separating input
    // exists (`pair(0)`).
    let findings = findings(
        PAIR,
        PAIR_OLD,
        "use invisible::pair;\n\n#[test]\nfn five() {\n    assert_eq!(pair(5), (5, true));\n}\n\n#[test]\nfn zero() {\n    assert_eq!(pair(0), (0, true));\n}\n",
    )?;
    let predicate = of_family(&findings, "predicate")?;
    assert_eq!(predicate.class, ExposureClass::Exposed, "{predicate:?}");
    assert_ne!(
        predicate.ripr.propagate.state,
        ripr::domain::StageState::Unknown,
        "{predicate:?}"
    );
    Ok(())
}

#[test]
fn a_tuple_tail_behind_an_early_return_is_credited_only_where_a_call_reaches_it()
-> Result<(), String> {
    // #16006 review: `pair(0)` passes the guard and separates `>` from `>=`
    // in the tuple. `pair(-1)` leaves through the guard, and an expected value
    // the test computes is no pin.
    let lib = "pub fn pair(a: i32) -> (i32, bool) {\n    if a < 0 { return (a, false); }\n    (a, a >= 0)\n}\n\npub fn tail() {}\n";
    let class = |asserts: &str| -> Result<ExposureClass, String> {
        let found = findings_at(
            lib,
            3,
            PAIR_OLD,
            &format!(
                "use invisible::pair;\n\nfn made() -> (i32, bool) {{\n    pair(0)\n}}\n\n#[test]\nfn pinned() {{\n{asserts}\n}}\n"
            ),
        )?;
        Ok(of_family(&found, "predicate")?.class.clone())
    };
    assert_eq!(
        class("    assert_eq!(pair(0), (0, true));")?,
        ExposureClass::Exposed
    );
    for asserts in [
        "    assert_eq!(pair(-1), (-1, false));",
        "    assert_eq!(pair(5), (5, true));",
        "    let _ = pair(0);\n    assert_eq!(pair(-1), (-1, false));",
        "    assert_eq!(pair(0), made());",
    ] {
        assert_ne!(class(asserts)?, ExposureClass::Exposed, "{asserts}");
    }
    // The other exit may share the tuple's line, or the tuple's own `return`
    // may be the conditional one: `pair(0)` never builds the tuple.
    for (new, old) in [
        (
            "    if a <= 0 { return (a, true); } (a, a >= 0)",
            "    if a <= 0 { return (a, true); } (a, a > 0)",
        ),
        (
            "    if a > 0 { return (a, a >= 0); } (0, true)",
            "    if a > 0 { return (a, a > 0); } (0, true)",
        ),
    ] {
        let found = findings_at(
            &format!("pub fn pair(a: i32) -> (i32, bool) {{\n{new}\n}}\n\npub fn tail() {{}}\n"),
            2,
            old,
            "use invisible::pair;\n\n#[test]\nfn zero() {\n    assert_eq!(pair(0), (0, true));\n}\n",
        )?;
        let predicate = of_family(&found, "predicate")?;
        assert_ne!(
            predicate.class,
            ExposureClass::Exposed,
            "{new}: {predicate:?}"
        );
    }
    let branch_return = "pub fn pair(a: i32, b: i32) -> (bool, i32) {\n    if b > 1 { return (a >= 0, b); }\n    (true, b)\n}\n\npub fn tail() {}\n";
    let branch_findings = findings_at(
        branch_return,
        2,
        "a > 0",
        "use invisible::pair;\n\n#[test]\nfn reaches_branch() {\n    assert_eq!(pair(0, 3), (true, 3));\n}\n",
    )?;
    let branch_predicate = of_family(&branch_findings, "predicate")?;
    assert_eq!(
        branch_predicate.class,
        ExposureClass::Exposed,
        "{branch_predicate:?}"
    );
    Ok(())
}

#[test]
fn an_equivalent_boundary_rewrite_is_not_sent_after_a_missing_input() -> Result<(), String> {
    // `if x > 50 { 50 } else { x }` and `if x >= 50 { 50 } else { x }` agree
    // at every input, so no test could separate them. Saying "no test input
    // reaches a difference" would ask for a test that cannot exist. The
    // attribute keeps this owner outside the #11550 omission (which refuses
    // attributes it does not interpret), so the analyzed wording stays pinned.
    let findings = findings_at(
        "#[inline]\npub fn clamp_max(x: u32) -> u32 {\n    if x >= 50 { 50 } else { x }\n}\n\npub fn tail() {}\n",
        3,
        "    if x > 50 { 50 } else { x }",
        "use invisible::clamp_max;\n\n#[test]\nfn at() {\n    assert_eq!(clamp_max(50), 50);\n}\n",
    )?;
    assert!(!findings.is_empty(), "the changed owner should be analyzed");
    for finding in &findings {
        assert!(!reads_same_value(finding), "{finding:?}");
    }
    Ok(())
}

const OK_FEE: &str = "pub fn fee(x: u32) -> Result<u32, String> {\n    Ok(x * 3)\n}\n";
const ASYNC_OK_FEE: &str = "pub async fn fee(x: u32) -> Result<u32, String> {\n    Ok(x * 3)\n}\n";
const OK_FEE_OLD: &str = "    Ok(x * 2)";

fn same_value(finding: &Finding) -> bool {
    finding
        .ripr
        .infect
        .summary
        .contains("evaluate to the same value")
}

#[test]
fn an_ok_wrapped_owner_at_an_agreeing_input_does_not_expose_the_change() -> Result<(), String> {
    // #15414: `Ok(0 * 2)` and `Ok(0 * 3)` are both `Ok(0)`.
    let findings = findings(
        OK_FEE,
        OK_FEE_OLD,
        "#[test]\nfn zero() {\n    assert_eq!(invisible::fee(0), Ok(0));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn an_awaited_ok_wrapped_owner_at_an_agreeing_input_does_not_expose_the_change()
-> Result<(), String> {
    // #15414 acceptance shape 2: async owner, awaited path-qualified call.
    let findings = findings(
        ASYNC_OK_FEE,
        OK_FEE_OLD,
        "#[tokio::test]\nasync fn zero() {\n    assert_eq!(invisible::fee(0).await, Ok(0));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_literal_matches_pin_at_an_agreeing_input_does_not_expose_the_change() -> Result<(), String> {
    // #15414 acceptance shape 3: `matches!(fee(0), Ok(0))` holds on both versions.
    let findings = findings(
        OK_FEE,
        OK_FEE_OLD,
        "#[test]\nfn zero() {\n    assert!(matches!(invisible::fee(0), Ok(0)));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn an_ok_wrapped_owner_at_a_separating_input_keeps_the_credit() -> Result<(), String> {
    // Control: `Ok(4 * 3)` is `Ok(12)`, `Ok(4 * 2)` is `Ok(8)`.
    let findings = findings(
        OK_FEE,
        OK_FEE_OLD,
        "#[test]\nfn four() {\n    assert_eq!(fee(4), Ok(12));\n}\nuse invisible::fee;\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_literal_matches_pin_at_a_separating_input_is_not_read_as_invisible() -> Result<(), String> {
    // Control: the matches! reading must fold the asserted input, not skip it.
    let findings = findings(
        OK_FEE,
        OK_FEE_OLD,
        "#[test]\nfn four() {\n    assert!(matches!(invisible::fee(4), Ok(12)));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_changed_constructor_is_not_read_as_the_same_value() -> Result<(), String> {
    // Control: `Ok(x * 2)` -> `Err(x * 3)` carries the same payload at 0 in a
    // different variant; peeling each wrapper alone would call them equal.
    let lib = "pub fn fee(x: u32) -> Result<u32, u32> {\n    Err(x * 3)\n}\n";
    let findings = findings(
        lib,
        OK_FEE_OLD,
        "#[test]\nfn zero() {\n    assert_eq!(invisible::fee(0), Err(0));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn an_agreeing_input_wrapped_at_the_payload_width_is_not_read_as_the_same_value()
-> Result<(), String> {
    // Control: `x * 2 / 2` and `x * 3 / 3 + x % 2` differ at odd inputs and
    // agree at `3_000_000_000` in exact arithmetic, but there both products
    // overflow `u32`; the peel must keep the payload's declared width so the
    // fold refuses instead of calling them equal.
    let lib = "pub fn fee(x: u32) -> Result<u32, String> {\n    Ok(x * 3 / 3 + x % 2)\n}\n";
    let findings = findings(
        lib,
        "    Ok(x * 2 / 2)",
        "#[test]\nfn big() {\n    assert_eq!(invisible::fee(3_000_000_000), Ok(3_000_000_000));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn an_err_payload_keeps_the_error_type_width() -> Result<(), String> {
    // Control: an `Err` payload folds at `E` of `Result<T, E>`, not at `T`.
    // In `u64` the products below do not overflow and agree; in the real
    // `u32` error type they wrap, so the fold must refuse.
    let lib = "pub fn fee(x: u32) -> Result<u64, u32> {\n    Err(x * 3 / 3 + x % 2)\n}\n";
    let findings = findings(
        lib,
        "    Err(x * 2 / 2)",
        "#[test]\nfn big() {\n    assert_eq!(invisible::fee(3_000_000_000), Err(3_000_000_000));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn an_aliased_result_is_not_peeled() -> Result<(), String> {
    // Control: `-> Fee` hides the payload's `u8` width. `x * 2 / 2` overflows
    // at 200 while `x + x % 2` does not, so folding the payloads without the
    // width would call them equal at an input the test does tell apart.
    let lib =
        "pub fn fee(x: u8) -> Fee {\n    Ok(x + x % 2)\n}\n\npub type Fee = Result<u8, String>;\n";
    let findings = findings(
        lib,
        "    Ok(x * 2 / 2)",
        "#[test]\nfn big() {\n    assert_eq!(invisible::fee(200), Ok(200));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_rebound_matches_macro_is_not_read_as_the_same_value() -> Result<(), String> {
    // Control: a local `matches!` may rewrite the call it is given; this one
    // calls `fee(1)`, where the versions differ, so its written `fee(0)` is
    // not the input the assertion reaches.
    let findings = findings(
        OK_FEE,
        OK_FEE_OLD,
        "macro_rules! matches {\n    ($f:path, $x:expr, $p:pat) => { ::std::matches!($f($x + 1), $p) };\n    ($($t:tt)*) => { ::std::matches!($($t)*) };\n}\n\n#[test]\nfn zero() {\n    assert!(matches!(invisible::fee(0), Ok(0)));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

const FEE: &str = "pub fn fee(x: u32) -> u32 {\n    x * 3\n}\n";
const FEE_OLD: &str = "    x * 2";

#[test]
fn a_path_qualified_pin_neither_version_returns_does_not_expose_the_change() -> Result<(), String> {
    // #16400: `fee(4)` is 8 before and 12 after, so a pin on 99 fails on both
    // versions; the path-qualified spelling must not earn the credit the bare
    // call is already refused.
    let findings = findings(
        FEE,
        FEE_OLD,
        "#[test]\nfn four() {\n    assert_eq!(invisible::fee(4), 99);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_crate_rooted_pin_neither_version_returns_does_not_expose_the_change() -> Result<(), String> {
    let findings = findings(
        FEE,
        FEE_OLD,
        "#[test]\nfn four() {\n    assert_eq!(::invisible::fee(4), 99);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_bare_pin_neither_version_returns_does_not_expose_the_change() -> Result<(), String> {
    // Baseline for the qualified twins above (#12716).
    let findings = findings(
        FEE,
        FEE_OLD,
        "use invisible::fee;\n\n#[test]\nfn four() {\n    assert_eq!(fee(4), 99);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_path_qualified_pin_on_the_current_value_keeps_the_credit() -> Result<(), String> {
    // Control: `invisible::fee(4)` is 12 now and 8 before.
    let findings = findings(
        FEE,
        FEE_OLD,
        "#[test]\nfn four() {\n    assert_eq!(invisible::fee(4), 12);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const SOME_CHECK: &str = "pub fn check(x: i32) -> Option<bool> {\n    Some(x > 0)\n}\n";
const SOME_CHECK_OLD: &str = "    Some(x >= 0)";

#[test]
fn a_wrapped_bool_pin_at_an_agreeing_input_does_not_expose_the_change() -> Result<(), String> {
    // #16400: `Some(5 >= 0)` and `Some(5 > 0)` are both `Some(true)`.
    let findings = findings(
        SOME_CHECK,
        SOME_CHECK_OLD,
        "#[test]\nfn five() {\n    assert!(matches!(invisible::check(5), Some(true)));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_equality_at_an_agreeing_input_does_not_expose_the_change() -> Result<(), String> {
    let findings = findings(
        SOME_CHECK,
        SOME_CHECK_OLD,
        "use invisible::check;\n\n#[test]\nfn five() {\n    assert_eq!(check(5), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_pin_at_the_separating_input_keeps_the_credit() -> Result<(), String> {
    // Control: `Some(0 >= 0)` is `Some(true)`, `Some(0 > 0)` is `Some(false)`.
    let findings = findings(
        SOME_CHECK,
        SOME_CHECK_OLD,
        "#[test]\nfn zero() {\n    assert!(matches!(invisible::check(0), Some(false)));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_comparison_refuses_literals_outside_the_operand_width() -> Result<(), String> {
    for (ty, literal) in [("i32", "4_294_967_296"), ("u8", "256")] {
        // At 1 the old result is true and the new result is false: rustc
        // converts the out-of-range comparison operand to zero.
        let lib = format!(
            "#![allow(overflowing_literals)]\npub fn check(x: {ty}) -> Option<bool> {{\n    Some(x < {literal})\n}}\n"
        );
        let findings = findings_at(
            &lib,
            3,
            "    Some(x < 2)",
            "use invisible::check;\n\n#[test]\nfn one() {\n    assert_eq!(check(1), Some(false));\n}\n",
        )?;
        let finding = return_value(&findings)?;
        assert!(
            !same_value(finding),
            "{ty}: {}",
            finding.ripr.infect.summary
        );
    }
    Ok(())
}

#[test]
fn an_integer_return_pin_checks_literals_against_the_declared_width() -> Result<(), String> {
    for (ty, literal, expected, contradicted) in [
        ("i8", "128", "-128", false),
        ("u8", "256", "0", false),
        ("u8", "256", "1", false),
        ("i8", "-129", "127", false),
        ("i8", "-128i8.max(1)", "-1", false),
        ("i8", "-2i8.max(3)", "-3", false),
        ("i8", "-2i8.max(3)", "-2", true),
        ("i8", "-128", "0", true),
        ("i8", "-(128)", "0", true),
        ("i8", "127", "0", true),
        ("u8", "255", "0", true),
    ] {
        let lib = format!(
            "#![allow(overflowing_literals)]\npub fn check(x: {ty}) -> {ty} {{\n    if x == 1 {{ {literal} }} else {{ x }}\n}}\n"
        );
        let test = format!(
            "use invisible::check;\n\n#[test]\nfn one() {{\n    assert_eq!(check(1), {expected});\n}}\n"
        );
        let findings = findings_at(&lib, 3, "    if x == 1 { 2 } else { x }", &test)?;
        let finding = return_value(&findings)?;
        assert_eq!(
            finding
                .ripr
                .infect
                .summary
                .contains("statically contradicts"),
            contradicted,
            "{ty} {literal}: {}",
            finding.ripr.infect.summary
        );
    }
    Ok(())
}

#[test]
fn a_wrapped_bool_payload_that_overflows_its_operand_width_is_not_read_as_the_same_value()
-> Result<(), String> {
    // `x + 1` overflows `i32` at `i32::MAX`, so the current version panics in
    // a debug build where the baseline returns `Some(true)`: the pin can tell
    // the versions apart, and exact arithmetic must not fold them equal.
    let findings = findings(
        "pub fn check(x: i32) -> Option<bool> {\n    Some(x + 1 > 0)\n}\n",
        "    Some(x > 0)",
        "use invisible::check;\n\n#[test]\nfn max() {\n    assert_eq!(check(2147483647), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_payload_whose_product_overflows_is_not_read_as_the_same_value()
-> Result<(), String> {
    // `3_000_000 * 1000` does not fit `i32`.
    let findings = findings(
        "pub fn check(x: i32) -> Option<bool> {\n    Some(x * 1000 > 5000)\n}\n",
        "    Some(x > 0)",
        "use invisible::check;\n\n#[test]\nfn big() {\n    assert_eq!(check(3000000), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_payload_within_its_operand_width_is_read_as_the_same_value() -> Result<(), String>
{
    // Control: `3000 * 1000` fits `i32`, so both versions are `Some(true)`.
    let findings = findings(
        "pub fn check(x: i32) -> Option<bool> {\n    Some(x * 1000 > 5000)\n}\n",
        "    Some(x > 0)",
        "use invisible::check;\n\n#[test]\nfn big() {\n    assert_eq!(check(3000), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_payload_over_mixed_parameter_widths_is_not_read_as_the_same_value()
-> Result<(), String> {
    // No one operand width covers `i32` and `i64` parameters, so the peeled
    // boolean stays unread.
    let findings = findings(
        "pub fn check(x: i32, y: i64) -> Option<bool> {\n    Some(x > 1)\n}\n",
        "    Some(x > 0)",
        "use invisible::check;\n\n#[test]\nfn five() {\n    assert_eq!(check(5, 0), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn an_unsigned_wrapped_bool_payload_that_underflows_is_not_read_as_the_same_value()
-> Result<(), String> {
    // `0u32 - 1` underflows, so the current version panics in a debug build
    // where the baseline returns `Some(false)`.
    let findings = findings(
        "pub fn check(x: u32) -> Option<bool> {\n    Some(x - 1 > 0)\n}\n",
        "    Some(x > 0)",
        "use invisible::check;\n\n#[test]\nfn zero() {\n    assert_eq!(check(0), Some(false));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_tuple_bool_component_that_overflows_its_operand_width_is_not_read_as_the_same_value()
-> Result<(), String> {
    // `a + 1` overflows `i32` at `i32::MAX` in the bool component.
    let findings = findings(
        "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a + 1 > 0)\n}\n",
        "    (a, a > 0)",
        "use invisible::pair;\n\n#[test]\nfn max() {\n    assert_eq!(pair(2147483647), (2147483647, true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_peeled_tuple_bool_component_that_overflows_is_not_read_as_the_same_value() -> Result<(), String>
{
    let findings = findings(
        "pub fn pair(a: i32) -> Option<(i32, bool)> {\n    Some((a, a + 1 > 0))\n}\n",
        "    Some((a, a > 0))",
        "use invisible::pair;\n\n#[test]\nfn max() {\n    assert_eq!(pair(2147483647), Some((2147483647, true)));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_tuple_bool_component_within_its_operand_width_is_read_as_the_same_value() -> Result<(), String>
{
    // Control: `5 + 1 > 0` and `5 > 0` agree, and nothing overflows.
    let findings = findings(
        "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a + 1 > 0)\n}\n",
        "    (a, a > 0)",
        "use invisible::pair;\n\n#[test]\nfn five() {\n    assert_eq!(pair(5), (5, true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_payload_with_a_suffixed_literal_is_not_read_as_the_same_value()
-> Result<(), String> {
    // `255u8 + 1` overflows `u8` in the baseline at `check(2)`, though it
    // fits the `i32` parameter width; the suffix names a narrower type than
    // the guard, so the fold must not read the versions as agreeing.
    let findings = findings(
        "pub fn check(x: i32) -> Option<bool> {\n    Some(x > 0)\n}\n",
        "    Some((if x == 2 { 255u8 } else { 0 }) + 1 > 0)",
        "use invisible::check;\n\n#[test]\nfn two() {\n    assert_eq!(check(2), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_payload_with_unanchored_literal_arithmetic_is_not_read_as_the_same_value()
-> Result<(), String> {
    // The `+ 1` has no type link to the `u64` parameter, so its unsuffixed
    // literals compute in `i32`: `2147483647 + 1` overflows in the baseline at
    // `check(2)` though it fits `u64`, and the pin can tell the versions apart
    // (#16447 review).
    let findings = findings(
        "pub fn check(x: u64) -> Option<bool> {\n    Some(x > 0)\n}\n",
        "    Some((if x == 2 { 2147483647 } else { 0 }) + 1 > 0)",
        "use invisible::check;\n\n#[test]\nfn two() {\n    assert_eq!(check(2), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_wrapped_bool_payload_with_unanchored_literal_arithmetic_in_range_is_read_as_the_same_value()
-> Result<(), String> {
    // Control: `5 + 1` fits `i32` and `u64` alike, so both versions are
    // `Some(true)` at `check(2)`.
    let findings = findings(
        "pub fn check(x: u64) -> Option<bool> {\n    Some(x > 0)\n}\n",
        "    Some((if x == 2 { 5 } else { 0 }) + 1 > 0)",
        "use invisible::check;\n\n#[test]\nfn two() {\n    assert_eq!(check(2), Some(true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

const PAIR_RANGE: &str =
    "pub fn pair(x: i32) -> (i32, bool) {\n    (x, (0..=10).contains(&x))\n}\n";
const PAIR_RANGE_OLD: &str = "    (x, (0..=9).contains(&x))";

#[test]
fn a_tuple_bool_range_membership_at_an_agreeing_input_is_read_as_the_same_value()
-> Result<(), String> {
    // Membership cannot overflow and the bounds do no arithmetic, so the
    // guarded tuple component still reads `5` as inside both ranges.
    let findings = findings(
        PAIR_RANGE,
        PAIR_RANGE_OLD,
        "use invisible::pair;\n\n#[test]\nfn five() {\n    assert_eq!(pair(5), (5, true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_tuple_bool_range_membership_at_the_separating_input_keeps_the_credit() -> Result<(), String> {
    // Control: `10` is inside `0..=10` and outside `0..=9`.
    let findings = findings(
        PAIR_RANGE,
        PAIR_RANGE_OLD,
        "use invisible::pair;\n\n#[test]\nfn ten() {\n    assert_eq!(pair(10), (10, true));\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

const NARROW_FEE: &str = "type u32 = u8;\npub fn fee(x: u32) -> u32 {\n    x * 3\n}\n";

#[test]
fn a_qualified_pin_under_a_rebound_integer_name_keeps_the_credit() -> Result<(), String> {
    // #16447 review: `type u32 = u8;` makes `fee(100)` wrap to 44 now and 200
    // before, so the pin on 44 can tell the versions apart. The closed reader
    // folds `u32` by its spelling (300), so it must not withhold the pin.
    let findings = findings_at(
        NARROW_FEE,
        3,
        "    x * 2",
        "#[test]\nfn hundred() {\n    assert_eq!(invisible::fee(100), 44);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// #15529: only an assertion on the edited arm distinguishes these versions.
/// The threshold itself is unchanged even when it shares the signature line.
#[test]
fn a_whole_function_arm_edit_credits_only_calls_taking_that_arm() -> Result<(), String> {
    let before = "pub fn f(n: u32) -> u32 { if n > 5 { 1 } else { 2 } }";
    for (old, new, reached, other) in [("1", "3", 9, 5), ("2", "4", 5, 9)] {
        let after = before.replace(&format!("{{ {old} }}"), &format!("{{ {new} }}"));
        for (input, expected, class) in [
            (reached, old, ExposureClass::Exposed),
            (
                other,
                if other == 5 { "2" } else { "1" },
                ExposureClass::WeaklyExposed,
            ),
        ] {
            let test = format!(
                "use invisible::f;\n#[test]\nfn pins_value() {{\n    assert_eq!(f({input}), {expected});\n}}\n"
            );
            for (source, line, removed) in [
                (after.clone(), 1, before.to_owned()),
                (
                    format!("/// Choose by threshold.\n#[inline]\n{after} // returns a score"),
                    3,
                    format!("{before} // returns a score"),
                ),
            ] {
                let found = findings_at(&source, line, &removed, &test)?;
                let rows: Vec<_> = found
                    .iter()
                    .map(|f| {
                        (
                            f.probe.family.as_str(),
                            f.probe.before.as_deref(),
                            f.probe.expression.as_str(),
                            &f.class,
                        )
                    })
                    .collect();
                assert_eq!(
                    rows,
                    [("return_value", Some(old), new, &class)],
                    "{after}, f({input})"
                );
            }
        }
    }
    Ok(())
}

/// A digit shared with a different literal, or the condition's own threshold,
/// does not make the returned arm ambiguous. Only the other returned arm can.
#[test]
fn a_digit_inside_another_literal_is_not_a_repeated_arm() -> Result<(), String> {
    for (threshold, other, input, expected, class) in [
        (6, 17, 9, 11, ExposureClass::Exposed),
        (6, 17, 6, 17, ExposureClass::WeaklyExposed),
        // Both new arms spell 7; the arm column still places the edit
        // (#17463), and `fee(9) == 11` fails on the new owner.
        (6, 7, 9, 11, ExposureClass::Exposed),
        // The new arm `7` repeats the threshold, which is never returned.
        (7, 17, 9, 11, ExposureClass::Exposed),
        (7, 17, 6, 17, ExposureClass::WeaklyExposed),
    ] {
        let before = format!(
            "pub fn fee(n: i32) -> i32 {{ if n > {threshold} {{ 11 }} else {{ {other} }} }}"
        );
        let after = before.replace("{ 11 }", "{ 7 }");
        let test = format!(
            "use invisible::fee;\n#[test]\nfn price() {{\n    assert_eq!(fee({input}), {expected});\n}}\n"
        );
        let found = findings_at(&after, 1, &before, &test)?;
        let [finding] = found.as_slice() else {
            return Err(format!("expected one finding for {after}: {found:?}"));
        };
        assert_eq!(finding.probe.family.as_str(), "return_value");
        assert_eq!(finding.probe.expression, "7");
        assert_eq!(finding.class, class, "{after}, fee({input})");
    }
    Ok(())
}

#[test]
fn reversing_a_builtin_integer_condition_has_no_behavior_to_expose() -> Result<(), String> {
    let test = "#[test]\nfn at_six() {\n    assert_eq!(invisible::bucket(6), 2);\n}\n";
    let rows = findings(
        "pub fn bucket(n: u32) -> u32 {\n    if 6 < n { 1 } else { 2 }\n}\n",
        "    if n > 6 { 1 } else { 2 }",
        test,
    )?;
    assert!(rows.is_empty(), "{rows:?}");
    Ok(())
}

#[test]
fn integer_guard_reversal_requires_the_same_typed_operands_and_the_whole_line() -> Result<(), String>
{
    let test = "#[test]\nfn at_six() {\n    assert_eq!(invisible::bucket(6), 2);\n}\n";
    for (signature, old, new) in [
        ("pub fn bucket(n: u32) -> u32", "n > 5", "6 < n"),
        ("pub fn bucket(n: u32) -> u32", "n >= 6", "6 < n"),
        ("pub fn bucket(n: u32) -> u32", "n + 1 > 6", "6 < n + 1"),
        ("pub fn bucket(n: u32) -> u32", "5 > 6", "6 < 5"),
        (
            "pub fn bucket<T: PartialOrd<i32>>(n: T) -> u32 where i32: PartialOrd<T>",
            "n > 6",
            "6 < n",
        ),
    ] {
        let lib = format!("{signature} {{\n    if {new} {{ 1 }} else {{ 2 }}\n}}\n");
        let old = format!("    if {old} {{ 1 }} else {{ 2 }}");
        let rows = findings(&lib, &old, test)?;
        of_family(&rows, "predicate").map_err(|e| format!("{signature}, {old}: {e}"))?;
    }
    let rows = findings(
        "pub fn bucket(n: u32) -> u32 {\n    if 6 < n { 1 } else { 2 }\n}\n",
        "    if n > 6 { 1 } else { 3 }",
        test,
    )?;
    of_family(&rows, "predicate")?;
    Ok(())
}

#[test]
fn reversed_same_type_parameters_in_a_nonstrict_integer_guard_are_neutral() -> Result<(), String> {
    let rows = findings(
        "pub fn bucket(n: i16, m: i16) -> u32 {\n    if m >= n { 1 } else { 2 }\n}\n",
        "    if n <= m { 1 } else { 2 }",
        "#[test]\nfn equal() {\n    assert_eq!(invisible::bucket(-3, -3), 1);\n}\n",
    )?;
    assert!(rows.is_empty(), "{rows:?}");
    Ok(())
}

/// #11550 clamp: when both arms are the guard's own operands, they yield the
/// same value at the only input a strictness flip moves (the operands equal),
/// so no test can tell `n > max` from `n >= max`.
#[test]
fn a_strictness_flip_whose_arms_meet_at_the_boundary_has_no_behavior_to_expose()
-> Result<(), String> {
    let test = "#[test]\nfn clamps() {\n    assert_eq!(invisible::clamp(10, 5), 5);\n    assert_eq!(invisible::clamp(3, 5), 3);\n}\n";
    for (signature, old, new) in [
        (
            "pub fn clamp(n: usize, max: usize) -> usize",
            "n > max { max } else { n }",
            "n >= max { max } else { n }",
        ),
        (
            "pub fn clamp(n: usize, max: usize) -> usize",
            "n >= max { max } else { n }",
            "n > max { max } else { n }",
        ),
        (
            "pub fn clamp(n: usize, max: usize) -> usize",
            "n > max { max } else { n }",
            "max <= n { max } else { n }",
        ),
        (
            "pub fn clamp(n: usize, max: usize) -> usize",
            "n > max { n } else { max }",
            "n >= max { n } else { max }",
        ),
        (
            "pub fn clamp(n: i64, min: i64) -> i64",
            "n < min { min } else { n }",
            "n <= min { min } else { n }",
        ),
        (
            "pub fn clamp(n: u8, max: u8) -> u8",
            "n > 6 { 6 } else { n }",
            "n >= 6 { 6 } else { n }",
        ),
    ] {
        let lib = format!("{signature} {{\n    if {new}\n}}\n");
        let rows = findings(&lib, &format!("    if {old}"), test)?;
        assert!(rows.is_empty(), "{signature}, {old} -> {new}: {rows:?}");
    }
    Ok(())
}

/// The flip stays a predicate when an arm is not one of the guard's operands,
/// when the operand type is not a built-in integer, or when the edit also
/// changes anything besides the operator and operand order.
#[test]
fn a_strictness_flip_keeps_the_predicate_unless_both_arms_are_guard_operands() -> Result<(), String>
{
    let test = "#[test]\nfn clamps() {\n    assert_eq!(invisible::clamp(10, 5), 5);\n}\n";
    for (signature, old, new) in [
        (
            "pub fn clamp(n: u32, max: u32) -> u32",
            "n > max { max } else { n }",
            "n >= max { max } else { n + 1 }",
        ),
        (
            "pub fn clamp(n: u32, max: u32) -> u32",
            "n > max { max + 1 } else { n }",
            "n >= max { max + 1 } else { n }",
        ),
        (
            "pub fn clamp(n: u32, max: u32) -> u32",
            "n > 6 { 5 } else { n }",
            "n >= 6 { 5 } else { n }",
        ),
        (
            "pub fn clamp(n: u32, max: u32) -> u32",
            "n > max { max } else { n }",
            "n >= max { max } else { max }",
        ),
        (
            "pub fn clamp(n: u32, max: u32) -> u32",
            "n > max { max } else { n }",
            "n >= max { max } else { 0 }",
        ),
        (
            "pub fn clamp(n: f64, max: f64) -> f64",
            "n > max { max } else { n }",
            "n >= max { max } else { n }",
        ),
        (
            "pub fn clamp(n: u32, max: u32) -> u32",
            "n == max { max } else { n }",
            "n != max { max } else { n }",
        ),
        (
            "pub fn clamp(n: u32, max: u32) -> u32",
            "n > max { max } else { n }",
            "n >= max { max } else { { n } }",
        ),
    ] {
        let lib = format!("{signature} {{\n    if {new}\n}}\n");
        let rows = findings(&lib, &format!("    if {old}"), test)?;
        of_family(&rows, "predicate").map_err(|e| format!("{signature}, {old} -> {new}: {e}"))?;
    }
    Ok(())
}

#[test]
fn integer_spelling_bound_to_a_custom_type_keeps_the_predicate() -> Result<(), String> {
    let lib = "pub struct u32(pub i32);
impl PartialEq for u32 { fn eq(&self, rhs: &Self) -> bool { self.0 == rhs.0 } }
impl PartialOrd for u32 { fn partial_cmp(&self, rhs: &Self) -> Option<std::cmp::Ordering> { self.0.partial_cmp(&rhs.0) } }
pub fn bucket(n: u32, m: u32) -> i32 {
    if m < n { 1 } else { 2 }
}
";
    let rows = findings_at(
        lib,
        5,
        "    if n > m { 1 } else { 2 }",
        "#[test]\nfn equal() {\n    assert_eq!(invisible::bucket(invisible::u32(6), invisible::u32(6)), 2);\n}\n",
    )?;
    of_family(&rows, "predicate")?;
    Ok(())
}

#[test]
fn a_second_target_can_rebind_the_integer_and_observe_the_comparison_receiver() -> Result<(), String>
{
    let lib =
        "pub fn pick(left: u32, right: u32) -> i32 {\n    if right < left { 1 } else { 2 }\n}\n";
    let old = "    if left > right { 1 } else { 2 }";
    let test = r#"
mod wrapped {
    use std::cmp::Ordering;
    use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
    static RECEIVER: AtomicI32 = AtomicI32::new(0);
    #[allow(non_camel_case_types)]
    #[derive(PartialEq)]
    struct u32(i32);
    impl PartialOrd for u32 {
        fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
            RECEIVER.store(self.0, SeqCst);
            self.0.partial_cmp(&rhs.0)
        }
    }
    INCLUDE_SHARED_FILE
    #[test]
    fn original_receiver() {
        assert_eq!(pick(u32(12), u32(9)), 1);
        assert_eq!(RECEIVER.load(SeqCst), 12);
    }
}
"#;
    for mount in [
        r#"include!("../src/lib.rs");"#,
        r#"macro_rules! load { () => { include!("../src/lib.rs"); } } load!();"#,
        r#"use std::include as load; load!("../src/lib.rs");"#,
    ] {
        let rows = findings(lib, old, &test.replace("INCLUDE_SHARED_FILE", mount))?;
        of_family(&rows, "predicate").map_err(|err| format!("{mount}: {err}"))?;
    }
    Ok(())
}

/// The guard and the returned arm spell the same value. Only the guard
/// changed, so the call inside it cannot borrow the unchanged arm's sink.
#[test]
fn a_guard_operand_cannot_claim_an_identically_spelled_return_arm() -> Result<(), String> {
    let after =
        "pub fn f(n: u32) -> Option<u32> { if Some(n) == Some(3) { Some(3) } else { None } }";
    let before = after.replace("== Some(3)", "== Some(1)");
    let test = "use invisible::f;\n#[test]\nfn pins() {\n    assert_eq!(f(3), Some(3));\n}\n";
    let found = findings_at(after, 1, &before, test)?;
    let call = return_value(&found)?;
    assert_eq!(call.probe.expression, "Some(3)");
    let sinks: Vec<_> = call
        .flow_sinks
        .iter()
        .map(|sink| sink.text.as_str())
        .collect();
    assert_eq!(sinks, [after.trim_start_matches("pub ")]);
    Ok(())
}

const REBOUND_SATURATING_DELAY: &str = "#[allow(non_camel_case_types)]\ntype u64 = u8;\n\npub fn delay_ms(n: u64) -> u64 {\n    200u8.saturating_add(n + 1).max(10)\n}\n";

#[test]
fn a_rebound_integer_name_at_a_saturating_input_reads_weakly_exposed() -> Result<(), String> {
    // #19786: both versions saturate at 255 for `delay_ms(60)`, but the fold
    // reads `u64` in its built-in range and falsely treats the change as exposed.
    let findings = findings_at(
        REBOUND_SATURATING_DELAY,
        5,
        "    200u8.saturating_add(n).max(10)",
        "use invisible::delay_ms;\n\n#[test]\nfn t() {\n    assert_eq!(delay_ms(60), 255);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_clean_integer_name_still_folds_saturating_agreement_at_the_asserted_input()
-> Result<(), String> {
    let lib = "pub fn delay_ms(n: u8) -> u8 {\n    200u8.saturating_add(n + 1).max(10)\n}\n";
    let findings = findings_at(
        lib,
        2,
        "    200u8.saturating_add(n).max(10)",
        "use invisible::delay_ms;\n\n#[test]\nfn t() {\n    assert_eq!(delay_ms(60), 255);\n}\n",
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_bare_integer_pin_requires_an_unshadowed_width() -> Result<(), String> {
    for (declaration, contradicted) in [
        ("type u32 = u8;", false),
        ("", true),
        ("type i16 = i8;", true),
        ("use std::collections::*;", true),
    ] {
        let lib = format!("{declaration}\npub fn fee(x: u32) -> u32 {{\n    x * 3\n}}\n");
        let results = findings_at(
            &lib,
            3,
            "    x * 2",
            "use invisible::fee;\n#[test]\nfn price() {\n    assert_eq!(fee(100), 44);\n}\n",
        )?;
        let finding = return_value(&results)?;
        if !contradicted {
            assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
        }
        assert_eq!(
            finding
                .ripr
                .infect
                .summary
                .contains("statically contradicts"),
            contradicted,
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn wrapped_bool_arithmetic_requires_an_unshadowed_width() -> Result<(), String> {
    for (declaration, agrees) in [
        ("type i32 = i8;", false),
        ("", true),
        ("type i16 = i8;", true),
        ("use std::collections::*;", true),
    ] {
        let lib = format!(
            "{declaration}\npub fn check(x: i32) -> Option<bool> {{\n    Some(x * 2 > 0)\n}}\n"
        );
        let test = format!(
            "use invisible::check;\n#[test]\nfn doubled() {{\n    assert_eq!(check(100), Some({agrees}));\n}}\n"
        );
        let results = findings_at(&lib, 3, "    Some(x > 1)", &test)?;
        let finding = return_value(&results)?;
        if !agrees {
            assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
        }
        assert_eq!(same_value(finding), agrees, "{finding:?}");
    }
    Ok(())
}

fn multiplier_finding(body: &str) -> Result<Finding, String> {
    multiplier_finding_with_items("fn zero() -> u32 { 0 }", body)
}

fn multiplier_finding_with_items(items: &str, body: &str) -> Result<Finding, String> {
    let findings = findings(
        "pub fn f(x: u32) -> u32 {\n    x * 3\n}\n",
        "    x * 2",
        &format!("use invisible::f;\n{items}\n#[test]\nfn checks() {{\n    {body}\n}}\n"),
    )?;
    return_value(&findings).cloned()
}

#[test]
fn zero_bound_locally_or_in_each_table_row_hides_a_multiplier_change() -> Result<(), String> {
    for body in [
        "assert_eq!(f(0), 0);",
        "let i: u32 = 0;\n    assert_eq!(f(i), 0);",
        "let i = 0; assert_eq!(invisible::f(i), 0);",
        "let i = (0x0_u32); assert_eq!(f(i), 0);",
        "let i = 3 - 3;\n    assert_eq!(f(i), 0);",
        "for i in [0, 0] { assert_eq!(f(i), 0); }",
        "for (i, want) in [(0, 0)] { assert_eq!(f(i), want); }",
    ] {
        let finding = multiplier_finding(body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert!(
            reads_same_value(&finding),
            "{body}: {:?}",
            finding.ripr.infect
        );
    }
    Ok(())
}

#[test]
fn an_unread_multiplier_input_stays_weak_without_claiming_equal_values() -> Result<(), String> {
    for body in [
        "let i = zero();\n    assert_eq!(f(i), 0);",
        "assert_eq!(f(zero()), 0);",
        "let i = zero(); assert_eq!(invisible::f(i), 0);",
        "let i = 4;\n    { let i = zero(); assert_eq!(f(i), 0); }",
        "for i in [zero()] { assert_eq!(f(i), 0); }",
        "for (i, want) in [(0, 0), (zero(), 0)] { assert_eq!(f(i), want); }",
        "for (i, want) in [(zero(), 0), (0, 0)] { assert_eq!(f(i), want); }",
    ] {
        let finding = multiplier_finding(body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert!(
            finding
                .ripr
                .infect
                .summary
                .contains("No asserted input was established"),
            "{body}: {:?}",
            finding.ripr.infect
        );
    }
    for (items, body) in [
        (
            "use std::process::exit as stop;",
            "for i in [4, stop(0)] { assert_eq!(f(i), 8); }",
        ),
        (
            "fn stop() -> u32 { std::process::exit(0) }",
            "for i in [4, stop()] { assert_eq!(f(i), 8); }",
        ),
        (
            "fn zero() -> u32 { 0 }",
            "let r#zero = || std::process::exit(0); for i in [4, zero()] { assert_eq!(f(i), 8); }",
        ),
        (
            "macro_rules! stop { () => { return } }",
            "for i in [4, stop!()] { assert_eq!(f(i), 8); }",
        ),
        (
            "",
            "for (i, want) in [(0, 0), #[cfg(any())] (4, 8)] { assert_eq!(f(i), want); }",
        ),
    ] {
        let finding = multiplier_finding_with_items(items, body)?;
        assert_eq!(finding.ripr.infect.state, StageState::Weak, "{body}");
        assert_eq!(finding.ripr.infect.confidence, Confidence::Low, "{body}");
    }
    // A range may also lack execution evidence; infection alone cannot grant
    // exposure to a range whose supplied value has not been established.
    let range = multiplier_finding("for i in 0..1 { assert_eq!(f(i), 0); }")?;
    assert_ne!(range.class, ExposureClass::Exposed, "{:?}", range.ripr);
    let exits_before_loop =
        multiplier_finding("for (i, want) in [(4, 8), (return, 0)] { assert_eq!(f(i), want); }")?;
    assert_eq!(exits_before_loop.ripr.infect.state, StageState::Weak);
    assert_eq!(exits_before_loop.ripr.infect.confidence, Confidence::Low);
    Ok(())
}

#[test]
fn a_known_nonzero_input_preserves_credit_for_a_multiplier_change() -> Result<(), String> {
    for body in [
        "let i = 4;\n    assert_eq!(f(i), 8);",
        "let i = 0x4_u32; assert_eq!(f(i), 8);",
        "let\n i = 4; assert_eq!(f(i), 8);",
        "for (i, want) in [(4, 8), (0x0_u32, 0)] { assert_eq!(f(i), want); }",
        "for (i, want) in [(0x0_u32, 0), (4, 8)] { assert_eq!(f(i), want); }",
        "for (i, want) in [((0), 0), (4, 8)] { assert_eq!(f(i), want); }",
        "let i = 6 - 2;\n    assert_eq!(f(i), 8);",
        "let i = 4;\n    assert_eq!(f(i), 8);\n    assert_eq!(f(i), 8);",
        "for (i, want) in [(0, 0), (4, 8)] { assert_eq!(f(i), want); }",
        "let i = zero();\n    assert_eq!(f(i), 0);\n    assert_eq!(f(4), 8);",
    ] {
        let finding = multiplier_finding(body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{body}: {:?}",
            finding.ripr
        );
    }
    // Other stages may cap exposure. Read the separating input at infection,
    // even beside an opaque row or a later, unrelated binding.
    for body in [
        "for (i, want) in [(4, 8), (zero(), 0)] { assert_eq!(f(i), want); }",
        "for (i, want) in [(zero(), 0), (4, 8)] { assert_eq!(f(i), want); }",
        "let row = (zero(), 0); for (i, want) in [row, (4, 8)] { assert_eq!(f(i), want); }",
        "let i = 4; let got = f(i); for i in [0] { assert_eq!(got, 8); }",
    ] {
        let finding = multiplier_finding(body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert_eq!(finding.ripr.infect.state, StageState::Yes, "{body}");
        assert_eq!(finding.ripr.infect.confidence, Confidence::Medium, "{body}");
    }
    Ok(())
}

#[test]
fn a_literal_first_integer_pin_reads_like_a_call_first_one() -> Result<(), String> {
    // `assert_eq!` is symmetric (#18248): `assert_eq!(44, fee(100))` fails on
    // both versions exactly like `assert_eq!(fee(100), 44)`.
    let lib = "pub fn fee(x: u32) -> u32 {\n    x * 3\n}\n";
    for (assertion, contradicted) in [
        ("assert_eq!(fee(100), 44);", true),
        ("assert_eq!(44, fee(100));", true),
        ("assert_eq!(300, fee(100));", false),
    ] {
        let test = format!("use invisible::fee;\n#[test]\nfn price() {{\n    {assertion}\n}}\n");
        let results = findings_at(lib, 2, "    x * 2", &test)?;
        let finding = return_value(&results)?;
        let reads_contradicted = finding
            .ripr
            .infect
            .summary
            .contains("statically contradicts");
        assert_eq!(reads_contradicted, contradicted, "{assertion}: {finding:?}");
        if contradicted {
            assert_ne!(finding.class, ExposureClass::Exposed, "{assertion}");
        } else {
            assert_eq!(finding.class, ExposureClass::Exposed, "{assertion}");
        }
    }
    Ok(())
}

#[test]
fn range_tails_refuse_wrapped_literals_and_keep_in_range_agreement() -> Result<(), String> {
    for (signature, before, after, call, expected, same) in [
        (
            "fn f(x: i8) -> Option<bool>",
            "Some((0..100).contains(&x))",
            "Some((0..300).contains(&x))",
            "60",
            "Some(true)",
            false,
        ),
        (
            "fn f(x: i8) -> Option<bool>",
            "Some((0..3).contains(&x))",
            "Some((0..4).contains(&x))",
            "1",
            "Some(true)",
            true,
        ),
        (
            "fn f(x: i8) -> Option<i16>",
            "Some(match x { 0 => 1, _ => 0 })",
            "Some(match x { 128 => 1, _ => 0 })",
            "-128",
            "Some(0)",
            false,
        ),
        (
            "fn f(x: i8) -> Option<i16>",
            "Some(match x { 0 => 1, _ => 0 })",
            "Some(match x { 1 => 1, _ => 0 })",
            "-128",
            "Some(0)",
            true,
        ),
        (
            "fn f(x: u8) -> Option<u8>",
            "Some((0..x).sum())",
            "Some((260..8).sum())",
            "0",
            "Some(0)",
            false,
        ),
        (
            "fn f(x: u8) -> Option<u8>",
            "Some((0..x).sum())",
            "Some((5..3).sum())",
            "0",
            "Some(0)",
            true,
        ),
    ] {
        let lib = format!("#![allow(overflowing_literals)]\npub {signature} {{\n    {after}\n}}\n");
        let test = format!(
            "use invisible::f;\n#[test]\nfn witness() {{\n    assert_eq!(f({call}), {expected});\n}}\n"
        );
        let findings = findings_at(&lib, 3, &format!("    {before}"), &test)?;
        let finding = return_value(&findings)?;
        assert_eq!(
            reads_same_value(finding),
            same,
            "{after}: {:?}",
            finding.ripr.infect
        );
    }
    Ok(())
}

#[test]
fn a_written_endpoint_that_converts_to_the_old_count_endpoint_is_no_infection() -> Result<(), String>
{
    for (old, new, expected) in [
        ("(0..44u8)", "(0..300u8)", "44"),
        ("(0..2)", "(0..4294967298)", "2"),
        ("(0u8..44)", "(0u8..0x12c)", "44"),
        ("(44u8..=45)", "(300u8..=45)", "2"),
        ("(0..128i8)", "(0..384i8)", "0"),
    ] {
        let lib = format!(
            "#![allow(overflowing_literals)]\npub fn f(_x: u8) -> u64 {{\n    {new}.count() as u64\n}}\n"
        );
        let test = format!(
            "use invisible::f;\n#[test]\nfn witness() {{\n    assert_eq!(f(0), {expected});\n}}\n"
        );
        let findings = findings_at(&lib, 3, &format!("    {old}.count() as u64"), &test)?;
        let finding = return_value(&findings)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{old} -> {new}: {finding:?}"
        );
        assert!(
            finding
                .ripr
                .infect
                .summary
                .contains("count the same primitive range"),
            "{old} -> {new}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_separating_count_and_an_independent_oracle_keep_their_credit() -> Result<(), String> {
    let lib = "#![allow(overflowing_literals)]\npub fn f(_x: u8) -> u32 {\n    (0..45u8).count() as u32\n}\npub fn other(x: u32) -> u32 {\n    x + 3\n}\n";
    let test = "use invisible::{f, other};\n#[test]\nfn witness() {\n    assert_eq!(f(0), 45);\n    assert_eq!(other(1), 4);\n}\n";
    for (line, old) in [(3, "    (0..44u8).count() as u32"), (6, "    x + 2")] {
        let findings = findings_at(lib, line, old, test)?;
        let finding = return_value(&findings)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    }
    let equal = lib
        .replace("(0..45u8)", "(0..44u8)")
        .replace("_x: u8", "x: u8");
    let equal_test = "use invisible::f;\n#[test]\nfn witness() { assert_eq!(f(44), 44); }\n";
    let findings = findings_at(&equal, 3, "    (0..x).count() as u32", equal_test)?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(reads_same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_custom_count_without_the_prelude_can_infer_a_wider_endpoint() -> Result<(), String> {
    let lib = "#![no_implicit_prelude]\nextern crate std;\ntrait Count { fn count(self) -> u64; }\nimpl Count for ::std::ops::Range<u64> { fn count(self) -> u64 { self.end } }\npub fn f(_x: u8) -> u64 {\n    (0..4294967298).count()\n}\n";
    let test = "use invisible::f;\n#[test]\nfn witness() { assert_eq!(f(0), 4294967298); }\n";
    let findings = findings_at(lib, 6, "    (0..2).count()", test)?;
    let finding = return_value(&findings)?;
    assert!(
        !finding
            .ripr
            .infect
            .summary
            .contains("count the same primitive range"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn only_prelude_attributes_in_the_count_owner_scope_can_defeat_its_agreement() -> Result<(), String>
{
    let old = "    (0..2).count() as u64";
    let body = "pub fn f(_x: u8) -> u64 {\n    (0..4294967298).count() as u64\n}\n";
    for (name, path, header, other, call, agrees) in [
        (
            "comment",
            "src/lib.rs",
            "#![allow(overflowing_literals)]\n// no_implicit_prelude\n",
            Vec::new(),
            "f",
            true,
        ),
        (
            "doc",
            "src/lib.rs",
            "#![allow(overflowing_literals)]\n/// no_core\n",
            Vec::new(),
            "f",
            true,
        ),
        (
            "string",
            "src/lib.rs",
            "#![allow(overflowing_literals)]\nconst NOTE: &str = \"prelude_import\";\n",
            Vec::new(),
            "f",
            true,
        ),
        (
            "unrelated attribute argument",
            "src/lib.rs",
            "#![allow(overflowing_literals)]\n#[doc = \"no_implicit_prelude\"]\n",
            Vec::new(),
            "f",
            true,
        ),
        (
            "inline sibling",
            "src/lib.rs",
            "#![allow(overflowing_literals)]\n#[no_implicit_prelude] mod other {}\n",
            Vec::new(),
            "f",
            true,
        ),
        (
            "out-of-line sibling",
            "src/lib.rs",
            "#![allow(overflowing_literals)]\nmod other;\n",
            vec![("src/other.rs", "#![no_implicit_prelude]\n")],
            "f",
            true,
        ),
        (
            "sibling declaration",
            "src/selected.rs",
            "",
            vec![(
                "src/lib.rs",
                "#![allow(overflowing_literals)]\n#[no_implicit_prelude] mod other {}\npub mod selected;\n",
            )],
            "selected::f",
            true,
        ),
        (
            "enclosing declaration",
            "src/selected.rs",
            "extern crate core;\ntrait Count { fn count(self) -> u64; }\nimpl Count for self::core::ops::Range<u64> { fn count(self) -> u64 { self.end } }\n",
            vec![("src/lib.rs", "#[no_implicit_prelude] pub mod selected;\n")],
            "selected::f",
            false,
        ),
    ] {
        let lib = format!("{header}{body}");
        let line = lib
            .lines()
            .position(|line| line.contains("4294967298"))
            .ok_or_else(|| format!("{name}: the changed count line is missing"))?
            + 1;
        let test =
            format!("use invisible::{call};\n#[test]\nfn witness() {{ assert_eq!(f(0), 2); }}\n");
        let results = findings_in_file(path, &lib, line, old, &test, &other)?;
        let finding = return_value(&results)?;
        assert_eq!(
            finding
                .ripr
                .infect
                .summary
                .contains("count the same primitive range"),
            agrees,
            "{name}: {finding:?}"
        );
        if agrees {
            assert_ne!(finding.class, ExposureClass::Exposed, "{name}: {finding:?}");
        }
    }
    Ok(())
}

#[test]
fn closure_tables_supply_multiplier_inputs_like_a_for_table() -> Result<(), String> {
    // `for_each` over an inline array and a closure called with literal
    // rows (#14215) run once per row, so they supply inputs the same way.
    for body in [
        "[0, 0].into_iter().for_each(|i| assert_eq!(f(i), 0));",
        "[(0, 0)].into_iter().for_each(|(i, want)| assert_eq!(f(i), want));",
        "let check = |i: u32, want: u32| assert_eq!(f(i), want); check(0, 0);",
    ] {
        let finding = multiplier_finding(body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert!(
            reads_same_value(&finding),
            "{body}: {:?}",
            finding.ripr.infect
        );
    }
    for body in [
        "[(4, 8), (0, 0)].into_iter().for_each(|(i, want)| assert_eq!(f(i), want));",
        "let check = |i: u32, want: u32| assert_eq!(f(i), want); check(4, 8); check(0, 0);",
    ] {
        let finding = multiplier_finding(body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
    }
    let unread = multiplier_finding(
        "[(zero(), 0)].into_iter().for_each(|(i, want)| assert_eq!(f(i), want));",
    )?;
    assert_eq!(unread.ripr.infect.state, StageState::Weak);
    assert_eq!(unread.ripr.infect.confidence, Confidence::Low);
    Ok(())
}

#[test]
fn an_unread_input_asserted_against_a_nonzero_product_keeps_credit() -> Result<(), String> {
    // A nonzero expected product cannot hold at both factors, so an input
    // the reader does not evaluate still separates the two versions.
    for (items, body) in [
        ("const Z: u32 = 4;", "assert_eq!(f(Z), 8);"),
        ("", "let (i, want) = (4, 8); assert_eq!(f(i), want);"),
        ("", "let i = if true { 4 } else { 0 }; assert_eq!(f(i), 8);"),
        ("", "let i = 0; let i = 4; assert_eq!(f(i), 8);"),
        ("", "let i = 0; { let i = 4; assert_eq!(f(i), 8); }"),
        ("", "let mut i = 0; i = 4; assert_eq!(f(i), 8);"),
        ("", "let mut i = 0; i += 4; assert_eq!(f(i), 8);"),
        ("", "let i = 0; let j = i + 4; assert_eq!(f(j), 8);"),
        (
            "fn four() -> u32 { 4 }",
            "let i = four(); assert_eq!(f(i), 8);",
        ),
        ("fn four() -> u32 { 4 }", "assert_eq!(8, f(four()));"),
    ] {
        let finding = multiplier_finding_with_items(items, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{body}: {:?}",
            finding.ripr
        );
    }
    // A macro that may rebind the input leaves it unread, and the nonzero
    // product still separates the versions.
    for body in [
        "let i=0; put!(i); assert_eq!(f(i), 8);",
        "for i in [0] { put!(i); assert_eq!(f(i), 8); }",
    ] {
        let finding = multiplier_finding_with_items(
            "macro_rules! put { ($n:ident) => { let $n = 4; } }",
            body,
        )?;
        assert_eq!(finding.ripr.infect.state, StageState::Yes, "{body}");
    }
    // Zero reaches the call through a binding the reader does not evaluate:
    // the asserted zero product places it there.
    for (items, body) in [
        ("const Z: u32 = 0;", "assert_eq!(f(Z), 0);"),
        ("", "let mut i = 4; i = 0; assert_eq!(f(i), 0);"),
        ("", "let i = zero(); let want = 0; assert_eq!(f(i), want);"),
    ] {
        let finding =
            multiplier_finding_with_items(&format!("fn zero() -> u32 {{ 0 }}\n{items}"), body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert_eq!(finding.ripr.infect.state, StageState::Weak, "{body}");
    }
    Ok(())
}

#[test]
fn a_wrapper_zero_is_not_read_as_a_zero_product_and_borrowed_rows_are_read() -> Result<(), String> {
    let items = "fn zero() -> u32 { 0 }\nfn four() -> u32 { 4 }\nfn remaining(total: u32) -> u32 { 12 - total }";
    // The asserted zero is the wrapper's result, at a nonzero product.
    for body in [
        "assert_eq!(remaining(f(four())), 0);",
        "let i = four(); assert_eq!(remaining(f(i)), 0);",
    ] {
        let finding = multiplier_finding_with_items(items, body)?;
        assert_eq!(finding.ripr.infect.state, StageState::Yes, "{body}");
    }
    // `.iter()` rows reach the owner as `*i`.
    for body in [
        "[0, 0].iter().for_each(|i| assert_eq!(f(*i), 0));",
        "[(0u32, 0u32)].iter().for_each(|(i, want)| assert_eq!(f(*i), *want));",
    ] {
        let finding = multiplier_finding_with_items(items, body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert!(
            reads_same_value(&finding),
            "{body}: {:?}",
            finding.ripr.infect
        );
    }
    for body in [
        "[(4u32, 8u32), (0, 0)].iter().for_each(|(i, want)| assert_eq!(f(*i), *want));",
        "let i = &4; assert_eq!(f(*i), 8);",
    ] {
        let finding = multiplier_finding_with_items(items, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

// #21148: a bare `-> bool` owner tested by a table of rows is folded at each
// row under its parameters' one shared integer width, as a wrapped boolean
// payload is (#16400).

const MULTIPLE: &str = "pub fn f(n: i32) -> bool {\n    n % 5 == 0\n}\n";
const MULTIPLE_OLD: &str = "    n % 10 == 0";

fn multiple_test(body: &str) -> String {
    format!("use invisible::f;\n\n#[test]\nfn holds() {{\n{body}\n}}\n")
}

#[test]
fn a_bool_owner_whose_table_rows_agree_on_both_versions_does_not_expose_the_change()
-> Result<(), String> {
    for body in [
        "    for (input, want) in [(9, false), (10, true)] {\n        assert_eq!(f(input), want);\n    }",
        "    for input in [11, 6] {\n        assert_eq!(f(input), false);\n    }",
        "    assert!(f(11) == false);",
        "    assert_eq!(f(9), false);\n    assert_eq!(f(10), true);",
    ] {
        let findings = findings(MULTIPLE, MULTIPLE_OLD, &multiple_test(body))?;
        let finding = return_value(&findings)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{body}: {finding:?}"
        );
    }
    // `n > 4 || n < 10` and `n > 4 && n < 10` agree at 5 and 9.
    let findings = findings(
        "pub fn f(n: i32) -> bool {\n    n > 4 && n < 10\n}\n",
        "    n > 4 || n < 10",
        &multiple_test("    assert_eq!(f(5), true);\n    assert_eq!(f(9), true);"),
    )?;
    let finding = return_value(&findings)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_bool_owner_row_that_separates_the_versions_keeps_the_credit() -> Result<(), String> {
    // `15 % 10 == 0` is false and `15 % 5 == 0` is true.
    for body in [
        "    for (input, want) in [(9, false), (15, true)] {\n        assert_eq!(f(input), want);\n    }",
        "    assert_eq!(f(15), true);",
        "    assert!(f(15));",
    ] {
        let findings = findings(MULTIPLE, MULTIPLE_OLD, &multiple_test(body))?;
        let finding = return_value(&findings)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
    }
    // Parameters of two widths leave no one guard, so the bool stays unread.
    let findings = findings(
        "pub fn f(n: i32, m: u8) -> bool {\n    n % 5 == m as i32\n}\n",
        "    n % 10 == m as i32",
        &multiple_test("    assert_eq!(f(11, 0), false);"),
    )?;
    let finding = return_value(&findings)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}

#[test]
fn a_bool_method_reading_a_narrower_field_is_not_read_at_the_parameters_width() -> Result<(), String>
{
    // `limit` is a `u8`: `100 + 200` overflows, so the old version panics and
    // the test notices the edit. At the width of `n` both versions are true.
    let reads_field = findings_at(
        "pub struct Meter {\n    pub limit: u8,\n}\n\nimpl Meter {\n    pub fn over(&self, n: i32) -> bool {\n        self.limit > 5 && n > 0\n    }\n}\n",
        7,
        "        self.limit + 200 > 5 && n > 0",
        "use invisible::Meter;\n\n#[test]\nfn holds() {\n    assert_eq!(Meter { limit: 100 }.over(1), true);\n}\n",
    )?;
    let finding = return_value(&reads_field)?;
    assert!(!same_value(finding), "{finding:?}");
    Ok(())
}
